use std::{path::PathBuf, time::Duration};

use audio_engine::{
    GraphNode,
    graph::{AudioBufferPool, DataValue, ProcessContext, Transport},
    modules::vst3::SandboxedVst3Node,
};
use bevy::{asset::AssetApp, pbr::StandardMaterial, prelude::*};
use tonarack::{
    audio::graph::NodeId,
    core::module::ModuleTypeComponent,
    modules::clap_host::{ClapHostState, ClapInstances},
};

const NUM_AUDIO_BLOCKS: usize = 10;
const FRAMES_PER_BLOCK: usize = 64;
const DEFAULT_SAMPLE_RATE: f64 = 44100.0;
const DEFAULT_CHANNELS: usize = 2;
const MAX_UPDATE_TICKS: usize = 100;
const TICK_SLEEP_MS: u64 = 50;

/// Returns the platform-specific dynamic library file name for a base crate name.
fn get_dylib_name(base: &str) -> String {
    if cfg!(target_os = "linux") {
        format!("lib{base}.so")
    } else if cfg!(target_os = "macos") {
        format!("lib{base}.dylib")
    } else {
        format!("{base}.dll")
    }
}

static BUILD_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Ensures the `tonband-plugin-host` sandbox daemon binary exists in the active target directory.
fn ensure_daemon_built() {
    let _guard = BUILD_MUTEX
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let resolved =
        audio_engine::modules::plugin_host_common::resolve_daemon_path("tonband-plugin-host");
    if resolved.is_file() {
        return;
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let host_manifest = manifest_dir.join("../tonband-plugin-host/Cargo.toml");
    let host_manifest_str = host_manifest.to_string_lossy().to_string();
    let mut args = vec![
        "build",
        "--offline",
        "-j",
        "2",
        "--manifest-path",
        &host_manifest_str,
    ];
    if !cfg!(debug_assertions) {
        args.push("--release");
    }

    let status = std::process::Command::new("cargo")
        .args(&args)
        .status()
        .expect("Failed to execute cargo build for tonband-plugin-host");
    assert!(
        status.success(),
        "cargo build for tonband-plugin-host failed"
    );

    let built_path =
        audio_engine::modules::plugin_host_common::resolve_daemon_path("tonband-plugin-host");
    assert!(
        built_path.is_file(),
        "tonband-plugin-host binary not found at {} after building",
        built_path.display()
    );
}

/// Locates a compiled plugin dylib or builds it deterministically via cargo if missing.
fn ensure_built(crate_name: &str, lib_name: &str) -> PathBuf {
    let _guard = BUILD_MUTEX
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };

    let find_path = || -> Option<PathBuf> {
        if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR") {
            let base = PathBuf::from(target_dir).join(profile);
            let direct = base.join(lib_name);
            if direct.exists() {
                return Some(direct);
            }
            let deps = base.join("deps").join(lib_name);
            if deps.exists() {
                return Some(deps);
            }
        }
        let mut current = manifest_dir.as_path();
        loop {
            let direct_path = current.join("target").join(profile).join(lib_name);
            if direct_path.exists() {
                return Some(direct_path);
            }
            let deps_path = current
                .join("target")
                .join(profile)
                .join("deps")
                .join(lib_name);
            if deps_path.exists() {
                return Some(deps_path);
            }
            for prof in [profile, "release", "debug"] {
                let build_root = current
                    .join("target")
                    .join(prof)
                    .join("build")
                    .join(crate_name);
                if build_root.is_dir() {
                    match std::fs::read_dir(&build_root) {
                        Ok(entries) => {
                            for entry in entries.flatten() {
                                let out_lib = entry.path().join("out").join(lib_name);
                                if out_lib.exists() {
                                    return Some(out_lib);
                                }
                            }
                        }
                        Err(err) => {
                            eprintln!("Warning: Failed to scan {}: {err}", build_root.display());
                        }
                    }
                }
            }
            if let Some(parent) = current.parent() {
                current = parent;
            } else {
                break;
            }
        }
        if crate_name == "tona" {
            if let Some(p) =
                audio_engine::modules::plugin_host_common::resolve_plugin_path("TonaRack.vst3")
            {
                return Some(p);
            }
            if let Some(p) =
                audio_engine::modules::plugin_host_common::resolve_plugin_path("TonaRack.clap")
            {
                return Some(p);
            }
        }
        None
    };

    if let Some(path) = find_path() {
        return path;
    }

    let mut args = vec!["build", "--offline", "-j", "2", "-p", crate_name];
    if crate_name == "tona" {
        args.push("--lib");
    }
    if !cfg!(debug_assertions) {
        args.push("--release");
    }

    let status = std::process::Command::new("cargo")
        .args(&args)
        .status()
        .expect("Failed to execute cargo build for test dependency");
    assert!(status.success(), "cargo build -p {crate_name} failed");

    find_path().unwrap_or_else(|| {
        panic!("Plugin dylib {lib_name} not found after building {crate_name}");
    })
}

/// Builds a headless Bevy app with minimal plugins, assets, and registered modules.
fn build_headless_bevy_app() -> App {
    // SAFETY: Setting environment variables in single-threaded test initialization before App creation.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "1");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::state::app::StatesPlugin);
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::diagnostic::DiagnosticsPlugin);
    app.add_plugins(bevy::log::LogPlugin {
        filter: "wgpu=error,naga=warn,tona=info".to_string(),
        ..default()
    });
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.add_plugins(bevy::audio::AudioPlugin::default());
    app.add_plugins(bevy::input::InputPlugin);
    app.init_asset::<bevy::render::mesh::skinning::SkinnedMeshInverseBindposes>();
    app.add_plugins(bevy::gizmos::GizmoPlugin);

    // Polyfill mesh/shader assets expected by SimulationPlugin in headless mode
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<StandardMaterial>();
    app.init_asset::<Image>();
    app.init_asset::<ColorMaterial>();
    app.init_asset::<Font>();

    let mut module_registry = tonarack::core::module::ModuleRegistry::default();
    tonarack::register_default_modules(&mut module_registry);
    app.insert_resource(module_registry);

    app.add_plugins(tonarack::GamePlugin);
    app
}

#[test]
fn test_self_hosting_clap_deterministic() {
    let dylib_name = get_dylib_name("tona");
    let plugin_path_buf = ensure_built("tona", &dylib_name);
    let plugin_path = plugin_path_buf.to_string_lossy().to_string();

    let mut app = build_headless_bevy_app();

    let node_id = NodeId::default();
    app.world_mut().spawn((
        tonarack::audio::graph::AudioNode,
        node_id,
        ModuleTypeComponent("CLAP Host".to_string()),
        ClapHostState {
            plugin_path: Some(plugin_path),
            plugin_state: None,
            plugin_format: tonarack::modules::clap_host::PluginFormat::CLAP,
        },
    ));

    let mut loaded = false;
    for _ in 0..MAX_UPDATE_TICKS {
        app.update();
        std::thread::sleep(Duration::from_millis(TICK_SLEEP_MS));

        if let Some(instances) = app.world().get_non_send::<ClapInstances>()
            && !instances.map.is_empty()
        {
            loaded = true;
            break;
        }
    }

    assert!(
        loaded,
        "TonaRack CLAP plugin should load into ClapInstances within timeout"
    );

    // Verify 10 consecutive audio blocks pump through a standalone CLAP host node without glitch or deadlock
    let (dest_tx, _dest_rx) = crossbeam_channel::unbounded();
    let mut clap_node = clack_host_node::ClapNode::new(
        None,
        None,
        vec![clack_host_node::AudioPortConfig {
            name: "Main In".into(),
            channels: DEFAULT_CHANNELS,
        }],
        vec![clack_host_node::AudioPortConfig {
            name: "Main Out".into(),
            channels: DEFAULT_CHANNELS,
        }],
        bevy::prelude::Entity::PLACEHOLDER.to_bits(),
        None,
        Some(dest_tx),
    )
    .expect("Failed to create standalone ClapNode");

    let mut pool = AudioBufferPool::default();
    let transport = Transport::default();
    let context = ProcessContext {
        sample_rate: DEFAULT_SAMPLE_RATE,
        channels: DEFAULT_CHANNELS,
        transport: &transport,
        delta_time: (1.0 / DEFAULT_SAMPLE_RATE) as f32,
        ..Default::default()
    };

    for block_idx in 0..NUM_AUDIO_BLOCKS {
        let input_samples = vec![0.3_f32; FRAMES_PER_BLOCK * DEFAULT_CHANNELS];
        let mut in_buf = pool.get_audio_buffer_zeroed(FRAMES_PER_BLOCK, DEFAULT_CHANNELS);
        in_buf.as_raw_mut().copy_from_slice(&input_samples);

        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(in_buf));

        let outputs = clap_node.process_buffer(batch, FRAMES_PER_BLOCK, &mut pool, &context);
        let out_list: Vec<_> = outputs.iter().collect();
        assert_eq!(
            out_list.len(),
            1,
            "Block {block_idx}: expected 1 output port from ClapNode"
        );
        let out_buf = out_list[0]
            .as_audio()
            .expect("Output port must contain valid AudioBuffer");
        assert_eq!(out_buf.frames(), FRAMES_PER_BLOCK);
        assert_eq!(out_buf.channels(), DEFAULT_CHANNELS);
        assert!(
            out_buf.as_raw().iter().all(|s| s.is_finite()),
            "Block {block_idx}: audio samples must all be finite"
        );
    }
}

#[test]
fn test_self_hosting_vst3_sandboxed() {
    ensure_daemon_built();
    let dylib_name = get_dylib_name("dummy_vst3");
    let plugin_path_buf = ensure_built("dummy_vst3", &dylib_name);
    let plugin_path = plugin_path_buf.to_string_lossy().to_string();

    let mut sandboxed_node = SandboxedVst3Node::new(plugin_path);
    assert!(
        sandboxed_node.rpc_tx.is_some(),
        "SandboxedVst3Node should establish RPC communication with host daemon"
    );
    assert!(
        sandboxed_node.mmap.is_some(),
        "SandboxedVst3Node should map shared memory ring buffer"
    );

    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let context = ProcessContext {
        channels: DEFAULT_CHANNELS,
        sample_rate: DEFAULT_SAMPLE_RATE,
        transport: &transport,
        delta_time: (1.0 / DEFAULT_SAMPLE_RATE) as f32,
        ..Default::default()
    };

    // Verify 10 consecutive audio blocks pump through SandboxedVst3Node via IPC ringbuffer
    for block_idx in 0..NUM_AUDIO_BLOCKS {
        let mut audio_in = pool.get_audio_buffer_zeroed(FRAMES_PER_BLOCK, DEFAULT_CHANNELS);
        audio_in.as_raw_mut().fill(0.25);

        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(audio_in));

        let outputs = sandboxed_node.process_buffer(batch, FRAMES_PER_BLOCK, &mut pool, &context);
        assert!(
            !outputs.is_empty(),
            "Block {block_idx}: outputs must not be empty"
        );

        let out_buf = outputs[0]
            .as_audio()
            .expect("Main output must contain AudioBuffer");
        assert_eq!(out_buf.frames(), FRAMES_PER_BLOCK);
        assert_eq!(out_buf.channels(), DEFAULT_CHANNELS);
        assert!(
            out_buf.as_raw().iter().all(|s| s.is_finite()),
            "Block {block_idx}: all output samples must be finite"
        );
    }

    // Verify spawning SandboxedVst3 inside a headless Bevy world runs smoothly
    let mut app = build_headless_bevy_app();
    let node_id = NodeId::default();
    app.world_mut().spawn((
        tonarack::audio::graph::AudioNode,
        node_id,
        ModuleTypeComponent("SandboxedVst3".to_string()),
    ));

    for _ in 0..5 {
        app.update();
    }
}

#[test]
fn test_self_hosting_tonarack_vst3_plugin() {
    ensure_daemon_built();
    let dylib_name = get_dylib_name("tona");
    let plugin_path_buf = ensure_built("tona", &dylib_name);
    let plugin_path = plugin_path_buf.to_string_lossy().to_string();

    let mut sandboxed_node = SandboxedVst3Node::new(plugin_path);
    sandboxed_node.handle_midi_event_impl(audio_engine::events::TimedMidiEvent {
        timing: 0,
        event: audio_engine::events::MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.9,
        },
    });

    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let context = ProcessContext {
        channels: DEFAULT_CHANNELS,
        sample_rate: DEFAULT_SAMPLE_RATE,
        transport: &transport,
        delta_time: (1.0 / DEFAULT_SAMPLE_RATE) as f32,
        ..Default::default()
    };

    let mut peak = 0.0_f32;
    for block_idx in 0..NUM_AUDIO_BLOCKS {
        let audio_in = pool.get_audio_buffer_zeroed(FRAMES_PER_BLOCK, DEFAULT_CHANNELS);
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(audio_in));

        let outputs = sandboxed_node.process_buffer(batch, FRAMES_PER_BLOCK, &mut pool, &context);
        assert!(
            !outputs.is_empty(),
            "Block {block_idx}: outputs must not be empty"
        );
        let out_buf = outputs[0]
            .as_audio()
            .expect("Main output must contain AudioBuffer");
        assert_eq!(out_buf.frames(), FRAMES_PER_BLOCK);
        assert_eq!(out_buf.channels(), DEFAULT_CHANNELS);
        for &s in out_buf.as_raw() {
            assert!(
                s.is_finite(),
                "Block {block_idx}: all output samples must be finite"
            );
            peak = peak.max(s.abs());
        }
    }
    assert!(
        peak > 1e-3,
        "Expected non-silent audio when hosting Tona as a VST3 plugin, got peak={peak}"
    );
}

fn ensure_clap_daemon_built() {
    let _guard = BUILD_MUTEX
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let resolved =
        audio_engine::modules::plugin_host_common::resolve_daemon_path("tonband-clap-host");
    if resolved.is_file() {
        return;
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let host_manifest = manifest_dir.join("../tonband-clap-host/Cargo.toml");
    let host_manifest_str = host_manifest.to_string_lossy().to_string();
    let mut args = vec![
        "build",
        "--offline",
        "-j",
        "2",
        "--manifest-path",
        &host_manifest_str,
    ];
    if !cfg!(debug_assertions) {
        args.push("--release");
    }
    let status = std::process::Command::new("cargo")
        .args(&args)
        .status()
        .expect("Failed to execute cargo build for tonband-clap-host");
    assert!(status.success(), "cargo build for tonband-clap-host failed");
}

const MODULATED_CHORDS: [[u8; 4]; 4] = [
    [48, 60, 63, 67],
    [44, 56, 60, 63],
    [41, 53, 56, 60],
    [43, 55, 58, 62],
];

#[test]
fn test_self_hosting_tonarack_vst3_and_clap_polyphonic_cutoff_modulation() {
    ensure_daemon_built();
    ensure_clap_daemon_built();
    let dylib_name = get_dylib_name("tona");
    let plugin_path_buf = ensure_built("tona", &dylib_name);
    let plugin_path = plugin_path_buf.to_string_lossy().to_string();

    // 1. Exercise out-of-process tonband-clap-host with polyphonic MIDI chord
    let mut clap_host_node = audio_engine::modules::clap_host::ClapNode::new(&plugin_path);
    for &note in &[60_u8, 63, 67, 70] {
        clap_host_node.handle_midi_event_impl(audio_engine::events::TimedMidiEvent {
            timing: 0,
            event: audio_engine::events::MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.85,
            },
        });
    }
    let mut clap_pool = AudioBufferPool::new();
    let transport = Transport::default();
    let clap_ctx = ProcessContext {
        channels: DEFAULT_CHANNELS,
        sample_rate: DEFAULT_SAMPLE_RATE,
        transport: &transport,
        delta_time: (1.0 / DEFAULT_SAMPLE_RATE) as f32,
        ..Default::default()
    };
    let mut clap_peak = 0.0_f32;
    for _ in 0..12 {
        let audio_in = clap_pool.get_audio_buffer_zeroed(256, DEFAULT_CHANNELS);
        let mut batch = clap_pool.get_data_batch(1);
        batch.push(DataValue::Audio(audio_in));
        let outs = clap_host_node.process_buffer(batch, 256, &mut clap_pool, &clap_ctx);
        let out_buf = outs[0].as_audio().expect("CLAP output AudioBuffer");
        for &s in out_buf.as_raw() {
            assert!(s.is_finite(), "CLAP sample must be finite");
            clap_peak = clap_peak.max(s.abs());
        }
    }
    assert!(
        clap_peak > 1e-3,
        "Out-of-process tonband-clap-host must synthesize non-silent polyphonic audio, got {clap_peak}"
    );

    // 2. Exercise out-of-process tonband-plugin-host (VST3) with polyphonic chords + audio-rate cutoff modulation
    let mut vst_node = SandboxedVst3Node::new(plugin_path);
    let cutoff_id = vst_node
        .param_name_to_id
        .get("cutoff")
        .copied()
        .expect("SandboxedVst3Node must expose a `cutoff` parameter ID") as f32;

    let export_wav_opt = match std::env::var("TONARACK_EXPORT_VST3_SNIPPET_WAV") {
        Ok(val) if !val.trim().is_empty() => Some(PathBuf::from(val)),
        Ok(_) | Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(raw)) => {
            panic!("TONARACK_EXPORT_VST3_SNIPPET_WAV is not valid UTF-8: {raw:?}")
        }
    };
    let block_frames = 256_usize;
    let duration_secs = if export_wav_opt.is_some() { 18.0 } else { 1.2 };
    let total_blocks =
        ((duration_secs * DEFAULT_SAMPLE_RATE) / block_frames as f64).ceil() as usize;
    let blocks_per_chord = ((4.5 * DEFAULT_SAMPLE_RATE) / block_frames as f64).round() as usize;

    let mut pool = AudioBufferPool::new();
    let mut all_samples = Vec::with_capacity(total_blocks * block_frames * DEFAULT_CHANNELS);
    let mut active_chord: Option<[u8; 4]> = None;

    for b in 0..total_blocks {
        let step_in_chord = b % blocks_per_chord.max(4);
        let chord_idx = (b / blocks_per_chord.max(4)) % MODULATED_CHORDS.len();
        if step_in_chord == 0 {
            if let Some(prev) = active_chord.take() {
                for note in prev {
                    vst_node.handle_midi_event_impl(audio_engine::events::TimedMidiEvent {
                        timing: 0,
                        event: audio_engine::events::MidiEvent::NoteOff {
                            channel: 0,
                            note,
                            velocity: 0.0,
                        },
                    });
                }
            }
            let next = MODULATED_CHORDS[chord_idx];
            for (i, &note) in next.iter().enumerate() {
                vst_node.handle_midi_event_impl(audio_engine::events::TimedMidiEvent {
                    timing: (i * 12) as u32,
                    event: audio_engine::events::MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity: 0.82,
                    },
                });
            }
            active_chord = Some(next);
        } else if step_in_chord == blocks_per_chord.saturating_sub(6)
            && let Some(prev) = active_chord.take()
        {
            for note in prev {
                vst_node.handle_midi_event_impl(audio_engine::events::TimedMidiEvent {
                    timing: 0,
                    event: audio_engine::events::MidiEvent::NoteOff {
                        channel: 0,
                        note,
                        velocity: 0.0,
                    },
                });
            }
        }

        let audio_in = pool.get_audio_buffer_zeroed(block_frames, DEFAULT_CHANNELS);
        let mut mod_buf = pool.get_audio_buffer_zeroed(block_frames, 1);
        for (f, dst) in mod_buf.as_raw_mut().iter_mut().enumerate() {
            let t = (b * block_frames + f) as f32 / DEFAULT_SAMPLE_RATE as f32;
            let lfo_slow = (core::f32::consts::TAU * 0.42 * t).sin();
            let lfo_shimmer = (core::f32::consts::TAU * 1.68 * t).sin() * 0.22;
            *dst = (0.48 + 0.34 * lfo_slow + lfo_shimmer).clamp(0.08, 0.92);
        }

        let mut batch = pool.get_data_batch(3);
        batch.push(DataValue::Audio(audio_in));
        batch.push(DataValue::Audio(mod_buf));
        batch.push(DataValue::Control(cutoff_id));

        let outs = vst_node.process_buffer(batch, block_frames, &mut pool, &clap_ctx);
        let out_buf = outs[0].as_audio().expect("VST3 output AudioBuffer");
        all_samples.extend_from_slice(out_buf.as_raw());
    }

    let mut peak = 0.0_f32;
    for &s in &all_samples {
        assert!(s.is_finite(), "Modulated VST3 output sample must be finite");
        peak = peak.max(s.abs());
    }
    assert!(
        peak > 0.01,
        "Expected rich modulated polyphonic audio from hosted TonaRack VST3, got peak={peak}"
    );

    if let Some(wav_path) = export_wav_opt {
        let frames = all_samples.len() / DEFAULT_CHANNELS;
        let fade_in = 882_usize;
        let fade_out = 4410_usize;
        // Subtle stereo Haas/chorus width + smooth boundary fades so stereo phase & true-peak are studio-grade
        let delay_frames = 17_usize;
        let orig = all_samples.clone();
        let mut max_abs = 0.0_f32;
        for f in 0..frames {
            let l = orig[f * 2];
            let delayed_r = if f >= delay_frames {
                orig[(f - delay_frames) * 2 + 1]
            } else {
                orig[f * 2 + 1]
            };
            let r = 0.72 * orig[f * 2 + 1] + 0.28 * delayed_r;
            let fi = if f < fade_in {
                f as f32 / fade_in as f32
            } else {
                1.0
            };
            let rem = frames.saturating_sub(1 + f);
            let fo = if rem < fade_out {
                rem as f32 / fade_out as f32
            } else {
                1.0
            };
            let env = fi * fo;
            all_samples[f * 2] = l * env;
            all_samples[f * 2 + 1] = r * env;
            max_abs = max_abs
                .max(all_samples[f * 2].abs())
                .max(all_samples[f * 2 + 1].abs());
        }
        if max_abs > 0.85 {
            let g = 0.85 / max_abs;
            for s in &mut all_samples {
                *s *= g;
            }
        }
        if let Some(parent) = wav_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).expect("create snippet parent dir");
        }
        let file = std::fs::File::create(&wav_path).expect("create VST3 snippet WAV");
        let mut writer = audio_engine::io::WavWriter::new(
            file,
            DEFAULT_SAMPLE_RATE as u32,
            DEFAULT_CHANNELS as u16,
            audio_engine::io::DitherType::None,
            audio_engine::io::BitDepth::Float32,
        )
        .expect("init WavWriter");
        writer
            .write_samples(&all_samples)
            .expect("write VST3 WAV samples");
        writer.finalize().expect("finalize VST3 WAV");
    }
}
