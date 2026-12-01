#![cfg(all(
    feature = "cxx",
    feature = "all_modules",
    not(any(target_arch = "wasm32", target_os = "none"))
))]
use std::sync::Arc;

use tonband::modules::{
    ara::{
        AraAccessible, RustAraDocumentController, RustAraDocumentControllerInterface, ara_bridge,
    },
    audio_clip::AudioClipNode,
};

#[test]
fn test_ara_bridge_integration() {
    let sample_data = Arc::new(vec![1.0, 2.0, 3.0, 4.0, 5.0]);
    let mut audio_sources = std::collections::BTreeMap::new();
    audio_sources.insert(1, sample_data);
    let rust_controller = RustAraDocumentController { audio_sources };

    // Create C++ controller
    let mut cpp_controller = ara_bridge::create_document_controller();

    // Set Rust controller
    ara_bridge::set_rust_controller(cpp_controller.as_mut().unwrap(), &rust_controller);

    // SAFETY: FFI call to ARA C++ bridge with valid controller.
    let result = unsafe { ara_bridge::request_audio_data(&cpp_controller, 1, 1, 3) };

    assert_eq!(result, &[2.0, 3.0, 4.0]);
}

#[test]
fn test_ara_process_audio_data() {
    let sample_data = Arc::new(vec![1.0, 2.0, 3.0, 4.0, 5.0]);
    let mut audio_sources = std::collections::BTreeMap::new();
    audio_sources.insert(1, sample_data);
    let rust_controller = RustAraDocumentController { audio_sources };

    // Create C++ controller
    let mut cpp_controller = ara_bridge::create_document_controller();

    // Set Rust controller
    ara_bridge::set_rust_controller(cpp_controller.as_mut().unwrap(), &rust_controller);

    // Call process data (zero-copy simulation)
    ara_bridge::process_audio_data(&cpp_controller, 1, 1, 3);
}

#[test]
fn test_audio_clip_ara_accessible() {
    let sample_data = Arc::new(vec![1.0, 2.0, 3.0, 4.0, 5.0]);
    let node = AudioClipNode {
        sample_data: Some(sample_data),
        channels: 1,
        sample_rate: 44_100.0,
        ..Default::default()
    };

    let samples = node.read_arbitrary_samples(1..4);
    assert_eq!(samples, &[2.0, 3.0, 4.0]);
}
#[test]
fn test_ara_interface_callback() {
    let rust_impl = RustAraDocumentControllerInterface::new();

    // Create C++ wrapper
    let mut wrapper = ara_bridge::create_rust_interface_wrapper(&rust_impl);

    // Call test function that simulates C++ calling the interface
    ara_bridge::test_call_notify_wrapper(wrapper.as_mut().unwrap());

    // Verify that the Rust implementation was called
    assert!(
        rust_impl
            .notified
            .load(core::sync::atomic::Ordering::SeqCst)
    );
}
#[test]
fn test_ara_analysis_callback() {
    let rust_impl = RustAraDocumentControllerInterface::new();

    // Create C++ wrapper
    let mut wrapper = ara_bridge::create_rust_interface_wrapper(&rust_impl);

    // Call test function that simulates C++ calling the analysis request
    ara_bridge::test_call_analysis_wrapper(wrapper.as_mut().unwrap());

    // Verify that the Rust implementation was called
    assert!(
        rust_impl
            .analysis_requested
            .load(core::sync::atomic::Ordering::SeqCst)
    );
}
