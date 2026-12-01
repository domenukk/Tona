#![cfg(target_arch = "wasm32")]
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen_test]
fn test_wasm_initialization() {
    let val = std::string::String::from("tona");
    assert_eq!(
        &val, "tona",
        "WASM string allocation and comparison successful"
    );
}

#[wasm_bindgen_test]
fn test_tona_app_creation() {
    use bevy::prelude::*;
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.update();
    assert!(
        app.world().contains_resource::<Time>(),
        "App World should contain Time resource after update"
    );
}
