use bevy::prelude::*;
use tonarack::modules::keyboard_input::KeyboardInputNode;

#[test]
fn test_keyboard_input_instantiation() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.add_plugins(bevy::audio::AudioPlugin::default());

    // Test instantiation
    let node = KeyboardInputNode::default();
    let definition = tonarack::audio::graph::GraphNode::definition(&node);

    assert_eq!(definition.inputs.len(), 0);
    assert_eq!(definition.outputs.len(), 1);
    assert_eq!(definition.outputs[0].name, "out");
    assert_eq!(
        definition.outputs[0].data_types,
        vec![tonarack::audio::graph::DataType::Midi]
    );
}
