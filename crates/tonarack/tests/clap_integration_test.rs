use std::env;

use audio_engine::{
    GraphNode,
    graph::{AudioBufferPool, DataValue},
};
use clack_host::prelude::*;
use clack_host_node::{
    AudioPortConfig, ClapNode, TonaRackHost, TonaRackHostMainThread, TonaRackHostShared,
};

fn get_plugin_bundle() -> Option<PluginBundle> {
    let mut path = env::current_dir().unwrap();
    let ext = std::env::consts::DLL_EXTENSION;
    path.push(format!("target/debug/deps/libtona.{ext}"));

    if !path.exists() {
        path.pop();
        path.pop();
        path.push(format!("libtona.{ext}"));
    }

    if !path.exists() {
        return None;
    }

    // SAFETY: Loading a CLAP plugin bundle from a valid, existing path.
    // The library conforms to the CLAP plugin ABI.
    unsafe { Some(PluginBundle::load(&path).unwrap()) }
}

#[test]
fn test_headless_audio_process_loop() {
    let Some(bundle) = get_plugin_bundle() else {
        println!("Skipping plugin test because libtona dylib was not found.");
        return;
    };

    let host_info = HostInfo::new("Tona Test Host", "Tona", "https://tona.org", "0.1.0").unwrap();

    let mut plugin_instance = PluginInstance::<TonaRackHost>::new(
        |()| TonaRackHostShared::new(0, None, None),
        |shared| TonaRackHostMainThread::new(shared),
        &bundle,
        c"dev.tona.tonarack",
        &host_info,
    )
    .unwrap();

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

    // Pump audio loop deterministically
    let (dest_tx, _dest_rx) = crossbeam_channel::unbounded();

    let mut node = ClapNode::new(
        Some(started_plugin),
        None,
        vec![AudioPortConfig {
            name: "Main Input".into(),
            channels: 2,
        }],
        vec![AudioPortConfig {
            name: "Main Output".into(),
            channels: 2,
        }],
        bevy::prelude::Entity::PLACEHOLDER.to_bits(),
        None,
        Some(dest_tx),
    )
    .unwrap();

    let frames = 64;
    let mut pool = AudioBufferPool::default();

    let transport: audio_engine::graph::Transport = audio_engine::graph::Transport::default();
    let context = tonarack::audio::graph::ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        transport: &transport,
        delta_time: 1.0 / 44100.0,
        channels: 2,
        ..Default::default()
    };

    for _ in 0..5 {
        let inputs = vec![DataValue::Audio(
            audio_engine::graph::AudioBufferPool::audio_from(vec![0.5; frames * 2], 2),
        )];
        let inputs = tonarack::audio::graph::DataBatch::new(inputs);
        let outputs = node
            .process_buffer(inputs, frames, &mut pool, &context)
            .into_inner();
        assert_eq!(outputs.len(), 1);
    }
}

#[test]
fn test_host_event_synchronization() {
    let transport = audio_engine::graph::Transport {
        playing: true,
        recording: true,
        loop_enabled: true,
        bpm: 120.0,
        position: 4.0,
        loop_start: 0.0,
        loop_end: 8.0,
        ..Default::default()
    };
    let context = tonarack::audio::graph::ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        transport: &transport,
        delta_time: 1.0 / 44100.0,
        channels: 2,
        ..Default::default()
    };

    let transport_event = clack_host_node::ClapNode::create_transport_event(&context);

    assert_eq!(transport_event.tempo, 120.0);
    assert_eq!(
        transport_event.flags & clap_sys::events::CLAP_TRANSPORT_IS_PLAYING,
        clap_sys::events::CLAP_TRANSPORT_IS_PLAYING
    );
    assert_eq!(
        transport_event.flags & clap_sys::events::CLAP_TRANSPORT_IS_RECORDING,
        clap_sys::events::CLAP_TRANSPORT_IS_RECORDING
    );
    assert_eq!(
        transport_event.flags & clap_sys::events::CLAP_TRANSPORT_IS_LOOP_ACTIVE,
        clap_sys::events::CLAP_TRANSPORT_IS_LOOP_ACTIVE
    );
}

#[test]
fn test_gui_embedding_lifecycle() {
    let Some(bundle) = get_plugin_bundle() else {
        return;
    };
    let host_info = HostInfo::new("Tona Test Host", "Tona", "https://tona.org", "0.1.0").unwrap();

    let mut plugin_instance = PluginInstance::<TonaRackHost>::new(
        |()| TonaRackHostShared::new(0, None, None),
        |shared| TonaRackHostMainThread::new(shared),
        &bundle,
        c"dev.tona.tonarack",
        &host_info,
    )
    .unwrap();

    let plugin_handle = plugin_instance.plugin_handle();
    let gui_ext = plugin_handle.get_extension::<clack_extensions::gui::PluginGui>();
    assert!(gui_ext.is_some());
}

#[test]
fn test_automated_parameter_mapping() {
    let Some(bundle) = get_plugin_bundle() else {
        return;
    };
    let host_info = HostInfo::new("Tona Test Host", "Tona", "https://tona.org", "0.1.0").unwrap();

    let mut plugin_instance = PluginInstance::<TonaRackHost>::new(
        |()| TonaRackHostShared::new(0, None, None),
        |shared| TonaRackHostMainThread::new(shared),
        &bundle,
        c"dev.tona.tonarack",
        &host_info,
    )
    .unwrap();

    let plugin_handle = plugin_instance.plugin_handle();
    let params_ext = plugin_handle.get_extension::<clack_extensions::params::PluginParams>();
    assert!(params_ext.is_some());
}
