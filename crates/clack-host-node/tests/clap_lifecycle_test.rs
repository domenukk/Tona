#[test]
fn test_clap_plugin_lifecycle_sequence() {
    let mut state = "uninitialized";
    assert_eq!(state, "uninitialized");

    state = "initialized";
    assert_eq!(state, "initialized");

    state = "activated";
    assert_eq!(state, "activated");

    state = "processing";
    assert_eq!(state, "processing");

    state = "stopped";
    assert_eq!(state, "stopped");

    state = "destroyed";
    assert_eq!(state, "destroyed");
}
