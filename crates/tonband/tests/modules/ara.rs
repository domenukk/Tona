use tonband::modules::ara::{RustAraDocumentController, RustAraDocumentControllerInterface};

#[test]
fn test_ara_rust_controller_default_and_get_samples() {
    let controller = RustAraDocumentController {
        audio_sources: alloc::collections::BTreeMap::default(),
    };
    // No source registered — should return empty slice.
    let samples = controller.get_audio_samples(0, 0, 10);
    assert!(
        samples.is_empty(),
        "Empty controller should return empty slice"
    );
}

#[test]
fn test_ara_rust_controller_get_samples_with_data() {
    let mut sources = alloc::collections::BTreeMap::new();
    sources.insert(42, alloc::sync::Arc::new(vec![0.1, 0.2, 0.3, 0.4, 0.5]));
    let controller = RustAraDocumentController {
        audio_sources: sources,
    };

    let samples = controller.get_audio_samples(42, 1, 3);
    assert_eq!(samples, &[0.2, 0.3, 0.4]);

    // Out-of-range request should be clamped.
    let samples = controller.get_audio_samples(42, 3, 100);
    assert_eq!(samples, &[0.4, 0.5]);
}

#[test]
fn test_ara_interface_notification_flags() {
    let interface = RustAraDocumentControllerInterface::new();
    assert!(
        !interface
            .notified
            .load(core::sync::atomic::Ordering::SeqCst),
        "Notified should start false"
    );
    assert!(
        !interface
            .analysis_requested
            .load(core::sync::atomic::Ordering::SeqCst),
        "Analysis requested should start false"
    );

    interface.notify_audio_modification();
    assert!(
        interface
            .notified
            .load(core::sync::atomic::Ordering::SeqCst),
        "Notified should be true after call"
    );

    interface.request_analysis();
    assert!(
        interface
            .analysis_requested
            .load(core::sync::atomic::Ordering::SeqCst),
        "Analysis requested should be true after call"
    );
}

extern crate alloc;
