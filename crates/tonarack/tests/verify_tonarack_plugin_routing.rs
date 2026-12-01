use std::env;

use audio_engine::{
    GraphNode,
    graph::{AudioBufferPool, DataValue},
};
use clack_host::prelude::*;
use clack_host_node::{
    AudioPortConfig, ClapNode, TonaRackHost, TonaRackHostMainThread, TonaRackHostShared,
};

#[test]
fn test_tona_plugin_multibus_routing() {
    let host_info = HostInfo::new("Tona Test Host", "Tona", "https://tona.org", "0.1.0").unwrap();

    let mut path = env::current_dir().unwrap();
    let ext = std::env::consts::DLL_EXTENSION;
    path.push(format!("target/debug/deps/libtona.{ext}"));

    if !path.exists() {
        path.pop();
        path.pop();
        path.push(format!("libtona.{ext}"));
    }

    if !path.exists() {
        println!("Skipping plugin routing test because libtona dylib was not found.");
        return;
    }

    // SAFETY: Loading a CLAP plugin bundle from a validated file path.
    // The plugin library conforms to the CLAP ABI.
    let bundle = unsafe { PluginBundle::load(&path).unwrap() };

    let plugin_instance = PluginInstance::<TonaRackHost>::new(
        |()| TonaRackHostShared::new(0, None, None),
        |shared| TonaRackHostMainThread::new(shared),
        &bundle,
        c"dev.tona.tonarack",
        &host_info,
    );

    let mut plugin_instance = plugin_instance.expect("Failed to instantiate TonaRack CLAP plugin");

    let config = PluginAudioConfiguration {
        sample_rate: 44100.0,
        min_frames_count: 32,
        max_frames_count: 128,
    };

    let started_plugin = plugin_instance
        .activate(
            |shared, _| clack_host_node::TonaRackHostAudioProcessor { shared },
            config,
        )
        .unwrap()
        .start_processing()
        .unwrap();

    let (dest_tx, dest_rx) = crossbeam_channel::unbounded();

    let mut node = ClapNode::new(
        Some(started_plugin),
        None,
        vec![
            AudioPortConfig {
                name: "Main Input".into(),
                channels: 2,
            },
            AudioPortConfig {
                name: "Sidechain".into(),
                channels: 1, // Mono sidechain
            },
        ],
        vec![
            AudioPortConfig {
                name: "Main Output".into(),
                channels: 2,
            },
            AudioPortConfig {
                name: "Aux Output".into(),
                channels: 2,
            },
        ],
        bevy::prelude::Entity::PLACEHOLDER.to_bits(),
        None,
        Some(dest_tx),
    )
    .unwrap();

    let frames = 64;
    let mut pool = AudioBufferPool::default();
    let inputs = vec![
        DataValue::Audio(audio_engine::graph::AudioBufferPool::audio_from(
            vec![0.5; frames * 2],
            2,
        )), // Main In
        DataValue::Audio(audio_engine::graph::AudioBufferPool::audio_from(
            vec![0.25; frames],
            1,
        )), // Sidechain
    ];

    let transport = audio_engine::graph::Transport::default();
    let context = tonarack::audio::graph::ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        transport: &transport,
        delta_time: 1.0 / 44100.0,
        channels: 2,
        budget_start_time: None,
        budget_micros: 0,
        parameters: &[],
        parameter_registry: &[],
        ..Default::default()
    };

    let inputs = tonarack::audio::graph::DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    // 2 outputs expected: Main Output (2 ch), Aux Output (2 ch)
    assert_eq!(outputs.len(), 2, "Expected 2 output buses (Main, Aux)");

    if let Some(DataValue::Audio(buf)) = outputs.first() {
        assert_eq!(
            buf.frames() * buf.channels(),
            frames * 2,
            "Main output frames mismatch"
        );
    } else {
        panic!("Expected Audio output on Main bus");
    }

    if let Some(DataValue::Audio(buf)) = outputs.get(1) {
        assert_eq!(
            buf.frames() * buf.channels(),
            frames * 2,
            "Aux output frames mismatch"
        );
    } else {
        panic!("Expected Audio output on Aux bus");
    }

    drop(node);
    dest_rx.recv().unwrap();
}
