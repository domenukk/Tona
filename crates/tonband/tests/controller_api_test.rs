#![cfg(feature = "std")]
use tonband::scripting::controller_api::{ControllerEngine, HardwareEvent};

#[test]
fn test_controller_api_fader() {
    let script = r"
        fn on_midi(msg) {
            // If it's a fader move (e.g., CC 1 on channel 0)
            if msg[0] == 176 && msg[1] == 1 {
                let val = msg[2].to_float() / 127.0;
                set_fader(0, val);
            }
        }
        
        fn on_sync_track(track_idx, name, color, param_val) {}
        fn on_grid_view_changed(offset_x, offset_y, width, height) {}
    ";

    let mut engine = ControllerEngine::new(script).expect("Failed to init engine");

    // Send CC 1, value 64
    engine.handle_midi(&[176, 1, 64]);

    let mut msgs = Vec::new();
    while let Ok(msg) = engine.outbound_messages.pop() {
        msgs.push(msg);
    }
    assert_eq!(msgs.len(), 1);
    match &msgs[0] {
        HardwareEvent::UpdateFader(ch, val) => {
            assert_eq!(*ch, 0);
            assert!((*val - 64.0 / 127.0).abs() < 0.001);
        }
        _ => panic!("Expected UpdateFader"),
    }
}

#[test]
fn test_controller_api_sync_track() {
    let script = r#"
        fn on_midi(msg) {}
        
        fn on_sync_track(track_idx, name, color, param_val) {
            set_display_text(track_idx, name + " " + color);
        }
        
        fn on_grid_view_changed(offset_x, offset_y, width, height) {}
    "#;

    let mut engine = ControllerEngine::new(script).expect("Failed to init engine");

    engine.sync_track_state(2, "Synth", "#FF0000", 0.8);

    let mut msgs = Vec::new();
    while let Ok(msg) = engine.outbound_messages.pop() {
        msgs.push(msg);
    }
    assert_eq!(msgs.len(), 1);
    match &msgs[0] {
        HardwareEvent::UpdateDisplay(ch, text) => {
            assert_eq!(*ch, 2);
            assert_eq!(text, "Synth #FF0000");
        }
        _ => panic!("Expected UpdateDisplay"),
    }
}

#[test]
fn test_controller_api_grid_view() {
    let script = r"
        fn on_midi(msg) {}
        fn on_sync_track(track_idx, name, color, param_val) {}
        
        fn on_grid_view_changed(offset_x, offset_y, width, height) {
            // Light up the top-left corner of the grid to show it's active
            set_grid_color(offset_y, offset_x, 255, 0, 0);
        }
    ";

    let mut engine = ControllerEngine::new(script).expect("Failed to init engine");

    engine.update_grid_view(1, 2, 8, 8);

    let mut msgs = Vec::new();
    while let Ok(msg) = engine.outbound_messages.pop() {
        msgs.push(msg);
    }
    assert_eq!(msgs.len(), 1);
    match &msgs[0] {
        HardwareEvent::UpdateGridColor { row, col, r, g, b } => {
            assert_eq!(*row, 2);
            assert_eq!(*col, 1);
            assert_eq!(*r, 255);
            assert_eq!(*g, 0);
            assert_eq!(*b, 0);
        }
        _ => panic!("Expected UpdateGridColor"),
    }
}
