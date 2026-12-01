use bevy::prelude::*;
use tonarack::modules::core::{AudioModule, InputPort, OutputPort, PortDataType, SignalValue};

#[test]
fn test_core_components_instantiation() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.register_type::<SignalValue>();

    // Test Entity Spawn with Core Components
    let id = app
        .world_mut()
        .spawn((
            AudioModule {
                name: "Test".into(),
            },
            InputPort {
                name: "In".into(),
                data_type: PortDataType::Audio,
            },
            OutputPort {
                name: "Out".into(),
                data_type: PortDataType::Audio,
            },
            SignalValue::default(),
        ))
        .id();

    assert!(app.world().get::<AudioModule>(id).is_some());
    assert!(app.world().get::<SignalValue>(id).is_some());
}
