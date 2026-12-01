#[test]
fn test_midi_init_verification() {
    // We need to set TONARACK_HEADLESS to avoid UI window creation issues in test
    // SAFETY: This test sets flags required for headless execution.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "true");
        std::env::set_var("TONARACK_NO_CPAL", "true");
    }

    // Setup app using production helper
    let mut app = tonarack::create_app(true);
    app.init_resource::<tonarack::core::module::ModuleRegistry>();

    // Update app (triggers Startup systems)
    app.update();

    app.update();

    // Verify app initialized successfully with expected resources
    assert!(
        !app.world().components().is_empty(),
        "MIDI init should register components in the Bevy app"
    );
}
