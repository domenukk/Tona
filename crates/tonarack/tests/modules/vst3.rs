#[cfg(feature = "vst3")]
use audio_engine::modules::vst3::Vst3Node;

#[test]
#[cfg(feature = "vst3")]
fn test_tonarack_vst3_inception_routing() {
    use std::env;

    use audio_engine::{
        GraphNode,
        graph::{AudioBufferPool, ProcessContext},
    };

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
        path.exists(),
        "Expected TonaRack VST3 dylib to exist at {path:?} or via resolve_plugin_path(\"TonaRack.vst3\")"
    );

    // Initialize the VST3 node wrapped around our very own dynamically linked libtona
    let node_result = Vst3Node::new(path.to_str().unwrap());

    // Validate we successfully parsed the COM classes and initialized the processor
    assert!(
        node_result.is_ok(),
        "Failed to initialize Tona as a VST3 plugin"
    );

    let mut node = node_result.unwrap();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        ..Default::default()
    };

    let mut batch = pool.get_data_batch(1);
    batch.push(audio_engine::graph::DataValue::Audio(
        pool.get_audio_buffer(128, 2),
    ));

    // Process a frame to guarantee audio data flows through the IAudioProcessor natively
    let outputs = node.process_buffer(batch, 128, &mut pool, &context);

    // Because we just pumped silence into Tona, we should get 1 output stream back cleanly
    assert_eq!(outputs.len(), 1);
    let out_buf = outputs[0]
        .as_audio()
        .expect("VST3 Node did not emit audio output");
    assert_eq!(out_buf.frames(), 128);
    assert_eq!(out_buf.channels(), 2);
}

#[test]
#[cfg(not(feature = "vst3"))]
fn test_vst3_mock() {}
