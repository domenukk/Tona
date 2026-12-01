//! High-fidelity ARA 2 integration simulation.
//!
//! This module provides a high-fidelity simulated implementation of the ARA 2 (Audio Random Access) integration.
//! Since the official ARA SDK is not available in this environment, this implementation
//! uses a CXX bridge to accurately model the zero-copy data interaction between the audio engine
//! and an ARA-compatible plugin.
//!
//! The actual ARA SDK can be swapped in by replacing this bridge when the SDK is available.

extern crate alloc;

#[cxx::bridge]
mod ffi {
    // SAFETY: CXX-bridge FFI declarations; C++ upholds memory safety via its API contracts, Rust wrappers document per-call preconditions.
    unsafe extern "C++" {
        include!("ara/AraInterface.h");
        type AraDocumentController;
        type AraDocumentControllerInterface;
        type AraDocumentControllerInterfaceWrapper;

        // SAFETY: Caller guarantees `controller` is a valid reference and the returned slice does not outlive it.
        unsafe fn request_audio_data<'a>(
            controller: &'a AraDocumentController,
            source_id: u64,
            start_sample: u64,
            len: u64,
        ) -> &'a [f32];

        fn process_audio_data(
            controller: &AraDocumentController,
            source_id: u64,
            start_sample: u64,
            len: u64,
        );

        fn set_rust_controller_owned(
            controller: Pin<&mut AraDocumentController>,
            rust_controller: Box<RustAraDocumentController>,
        );

        #[must_use]
        fn create_document_controller() -> UniquePtr<AraDocumentController>;

        fn notify_audio_modification(interface: Pin<&mut AraDocumentControllerInterface>);
        fn request_analysis(interface: Pin<&mut AraDocumentControllerInterface>);

        fn create_rust_interface_wrapper_owned(
            rust_impl: Box<RustAraDocumentControllerInterface>,
        ) -> UniquePtr<AraDocumentControllerInterfaceWrapper>;
        fn test_call_notify(interface: Pin<&mut AraDocumentControllerInterface>);
        fn test_call_notify_wrapper(wrapper: Pin<&mut AraDocumentControllerInterfaceWrapper>);
        fn test_call_analysis_wrapper(wrapper: Pin<&mut AraDocumentControllerInterfaceWrapper>);
    }

    extern "Rust" {
        type RustAraDocumentController;
        fn get_audio_samples(
            self: &RustAraDocumentController,
            source_id: u64,
            start_sample: u64,
            len: u64,
        ) -> &[f32];

        type RustAraDocumentControllerInterface;
        fn notify_audio_modification(self: &RustAraDocumentControllerInterface);
        fn request_analysis(self: &RustAraDocumentControllerInterface);
    }
}

/// Public ARA 2 C++ bridge wrappers with RAII-owned Rust controller state and explicit safety contracts.
pub mod ara_bridge {
    use core::pin::Pin;

    pub use super::ffi::{
        AraDocumentController, AraDocumentControllerInterface,
        AraDocumentControllerInterfaceWrapper, create_document_controller,
        notify_audio_modification, process_audio_data, request_analysis,
        test_call_analysis_wrapper, test_call_notify, test_call_notify_wrapper,
    };

    /// Attaches an `Arc`-shared clone of `rust_controller` owned by `controller` in C++ so
    /// dropping the caller's `RustAraDocumentController` never leaves a dangling pointer.
    pub fn set_rust_controller(
        controller: Pin<&mut AraDocumentController>,
        rust_controller: &super::RustAraDocumentController,
    ) {
        super::ffi::set_rust_controller_owned(
            controller,
            alloc::boxed::Box::new(rust_controller.clone()),
        );
    }

    /// Creates a C++ `AraDocumentControllerInterfaceWrapper` owning an `Arc`-shared clone of `rust_impl`.
    #[must_use]
    pub fn create_rust_interface_wrapper(
        rust_impl: &super::RustAraDocumentControllerInterface,
    ) -> cxx::UniquePtr<AraDocumentControllerInterfaceWrapper> {
        super::ffi::create_rust_interface_wrapper_owned(alloc::boxed::Box::new(rust_impl.clone()))
    }

    /// Requests a zero-copy slice of audio sample data from `controller`.
    ///
    /// # Safety
    ///
    /// - `controller` must point to a validly constructed [`AraDocumentController`].
    /// - The returned slice borrows from the controller's `Arc<Vec<f32>>` source buffer and must
    ///   not outlive `controller` or a subsequent `set_rust_controller` replacement.
    #[must_use]
    pub unsafe fn request_audio_data(
        controller: &AraDocumentController,
        source_id: u64,
        start_sample: u64,
        len: u64,
    ) -> &[f32] {
        // SAFETY: Preconditions are upheld by the caller per `# Safety` above.
        unsafe { super::ffi::request_audio_data(controller, source_id, start_sample, len) }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RustAraDocumentController {
    pub audio_sources: alloc::collections::BTreeMap<u64, alloc::sync::Arc<alloc::vec::Vec<f32>>>,
}

impl RustAraDocumentController {
    #[must_use]
    pub fn get_audio_samples(&self, source_id: u64, start_sample: u64, len: u64) -> &[f32] {
        if let Some(data) = self.audio_sources.get(&source_id) {
            let start = usize::try_from(start_sample)
                .unwrap_or(data.len())
                .min(data.len());
            let end = usize::try_from(start_sample.saturating_add(len))
                .unwrap_or(data.len())
                .clamp(start, data.len());
            &data[start..end]
        } else {
            &[]
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RustAraDocumentControllerInterface {
    pub notified: alloc::sync::Arc<core::sync::atomic::AtomicBool>,
    pub analysis_requested: alloc::sync::Arc<core::sync::atomic::AtomicBool>,
}

impl RustAraDocumentControllerInterface {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn notify_audio_modification(&self) {
        self.notified
            .store(true, core::sync::atomic::Ordering::SeqCst);
    }

    pub fn request_analysis(&self) {
        self.analysis_requested
            .store(true, core::sync::atomic::Ordering::SeqCst);
    }
}

pub trait AraAccessible {
    fn read_arbitrary_samples(&self, sample_range: core::ops::Range<usize>) -> &[f32];
    fn notify_graph_modification(&mut self);
}

// NOLINT: CXX opaque bridge struct contains private `*const u8` marker; C++ controller owns its state exclusively on the audio thread.
#[expect(
    clippy::non_send_fields_in_send_ty,
    reason = "CXX-bridge opaque type has no Rust-visible fields; the deliberate unsafe impl Send is sound (see SAFETY below)"
)]
// SAFETY: opaque CXX-bridge type with no Rust-visible fields; only accessed via
// bridge functions with exclusive access on the audio thread.
unsafe impl Send for ara_bridge::AraDocumentController {}
// SAFETY: AraDocumentController is a CXX-bridge opaque type; the C++ side upholds thread-safety for shared (`&`) access on the audio thread.
unsafe impl Sync for ara_bridge::AraDocumentController {}

impl core::fmt::Debug for ara_bridge::AraDocumentController {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AraDocumentController").finish()
    }
}

impl core::fmt::Debug for ara_bridge::AraDocumentControllerInterface {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AraDocumentControllerInterface").finish()
    }
}
impl core::fmt::Debug for ara_bridge::AraDocumentControllerInterfaceWrapper {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AraDocumentControllerInterfaceWrapper")
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use alloc::{sync::Arc, vec};

    use super::*;

    #[test]
    fn test_get_audio_samples() {
        let sample_data = Arc::new(vec![1.0, 2.0, 3.0, 4.0, 5.0]);
        let mut audio_sources = alloc::collections::BTreeMap::new();
        audio_sources.insert(1, sample_data);
        let controller = RustAraDocumentController { audio_sources };

        let samples = controller.get_audio_samples(1, 1, 3);
        assert_eq!(samples, &[2.0, 3.0, 4.0]);

        let samples = controller.get_audio_samples(1, 3, 10);
        assert_eq!(samples, &[4.0, 5.0]);

        let samples = controller.get_audio_samples(1, 10, 5);
        assert_eq!(samples, &[] as &[f32]);
    }

    #[test]
    fn test_cxx_bridge_audio_request() {
        let sample_data = Arc::new(vec![1.0, 2.0, 3.0, 4.0, 5.0]);
        let mut audio_sources = alloc::collections::BTreeMap::new();
        audio_sources.insert(1, sample_data.clone());
        let rust_controller = RustAraDocumentController { audio_sources };

        let mut controller = ara_bridge::create_document_controller();
        ara_bridge::set_rust_controller(controller.pin_mut(), &rust_controller);
        let samples =
            // SAFETY: FFI call to ARA C++ bridge. controller and rust_controller are valid.
            unsafe { ara_bridge::request_audio_data(controller.as_ref().unwrap(), 1, 1, 3) };
        assert_eq!(samples, &[2.0, 3.0, 4.0]);

        // Verify zero-copy by checking that the pointer falls within the original allocation
        let orig_ptr = sample_data.as_ptr() as usize;
        let slice_ptr = samples.as_ptr() as usize;

        assert_eq!(
            slice_ptr,
            orig_ptr + core::mem::size_of::<f32>(),
            "Pointer should point directly into the original vector (zero-copy)"
        );
    }

    #[test]
    fn test_cxx_bridge_process_audio() {
        let sample_data = Arc::new(vec![1.0, 2.0, 3.0, 4.0, 5.0]);
        let mut audio_sources = alloc::collections::BTreeMap::new();
        audio_sources.insert(1, sample_data);
        let rust_controller = RustAraDocumentController { audio_sources };

        let mut controller = ara_bridge::create_document_controller();
        ara_bridge::set_rust_controller(controller.pin_mut(), &rust_controller);

        // This should not crash and just iterate over data
        let Some(controller_ref) = controller.as_ref() else {
            panic!("ARA document controller UniquePtr was null")
        };
        ara_bridge::process_audio_data(controller_ref, 1, 0, 5);
    }

    #[test]
    fn test_cxx_bridge_interface_callbacks() {
        let rust_interface = RustAraDocumentControllerInterface::new();
        let mut wrapper = ara_bridge::create_rust_interface_wrapper(&rust_interface);

        assert!(
            !rust_interface
                .notified
                .load(core::sync::atomic::Ordering::SeqCst)
        );
        ara_bridge::test_call_notify_wrapper(wrapper.pin_mut());
        assert!(
            rust_interface
                .notified
                .load(core::sync::atomic::Ordering::SeqCst)
        );

        assert!(
            !rust_interface
                .analysis_requested
                .load(core::sync::atomic::Ordering::SeqCst)
        );
        ara_bridge::test_call_analysis_wrapper(wrapper.pin_mut());
        assert!(
            rust_interface
                .analysis_requested
                .load(core::sync::atomic::Ordering::SeqCst)
        );
    }

    #[test]
    fn test_get_audio_samples_missing_source() {
        let audio_sources = alloc::collections::BTreeMap::new();
        let controller = RustAraDocumentController { audio_sources };

        // Non-existent source returns empty
        let samples = controller.get_audio_samples(99, 0, 10);
        assert!(
            samples.is_empty(),
            "Missing source should return empty slice"
        );
    }

    #[test]
    fn test_ara_u64_overflow_and_dropped_caller_controller_are_memory_safe() {
        let mut controller = ara_bridge::create_document_controller();
        {
            let sample_data = Arc::new(vec![0.25_f32, 0.5, 0.75, 1.0]);
            let mut audio_sources = alloc::collections::BTreeMap::new();
            audio_sources.insert(1, sample_data);
            let scoped_rust_ctrl = RustAraDocumentController { audio_sources };
            assert_eq!(
                scoped_rust_ctrl.get_audio_samples(1, u64::MAX, 16),
                &[] as &[f32]
            );
            assert_eq!(
                scoped_rust_ctrl.get_audio_samples(1, 2, u64::MAX),
                &[0.75, 1.0]
            );
            ara_bridge::set_rust_controller(controller.pin_mut(), &scoped_rust_ctrl);
        }
        // `scoped_rust_ctrl` is now dropped; C++ owns its `rust::Box` clone safely.
        let controller_ref = controller.as_ref().expect("valid controller");
        ara_bridge::process_audio_data(controller_ref, 1, 0, 4);
        ara_bridge::process_audio_data(controller_ref, 1, u64::MAX, 16);
    }
}
