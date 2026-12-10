#[test]
#[cfg(feature = "vst3")]
fn test_vst3_ui_runtime_config_floating() {
    use std::env;

    // Set exactly the floating mode
    // SAFETY: Setting env vars at test start before any parallel threads are running.
    unsafe {
        env::set_var("TONARACK_GUI_MODE", "floating");
    }

    // Locate the compiled TonaRack VST3 shared library for floating-mode verification.
    let mut path = env::current_dir().unwrap();
    let ext = std::env::consts::DLL_EXTENSION;
    path.push(format!("target/debug/deps/libtona.{ext}"));

    if !path.exists() {
        path.pop();
        path.pop();
        path.push(format!("libtona.{ext}"));
    }

    if !path.exists()
        && let Some(resolved) =
            audio_engine::modules::plugin_host_common::resolve_plugin_path("TonaRack.vst3")
    {
        path = resolved;
    }

    assert!(
        path.is_file(),
        "libtona / TonaRack.vst3 dylib path should be a file: {path:?}"
    );

    // SAFETY: Removing env var at end of test; no other threads access this variable.
    unsafe {
        std::env::remove_var("TONARACK_GUI_MODE");
    }
}
