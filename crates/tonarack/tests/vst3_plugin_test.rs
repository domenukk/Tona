//! Integration tests for Tona hosted as a VST3 plugin via nih-plug.
#![cfg(feature = "nih-plug")]

use nih_plug::prelude::*;
use tonarack::{audio::transport_layout::PluginTransportLayout, vst3_plugin::TonaRackVst3Plugin};

struct MockInitContext;

impl InitContext<TonaRackVst3Plugin> for MockInitContext {
    fn plugin_api(&self) -> PluginApi {
        PluginApi::Vst3
    }
    fn execute(&self, _task: ()) {}
    fn set_latency_samples(&self, _samples: u32) {}
    fn set_current_voice_capacity(&self, _capacity: u32) {}
}

struct MockProcessContext {
    transport: Transport,
    events: std::collections::VecDeque<NoteEvent<()>>,
}

impl ProcessContext<TonaRackVst3Plugin> for MockProcessContext {
    fn transport(&self) -> &Transport {
        &self.transport
    }
    fn next_event(&mut self) -> Option<NoteEvent<()>> {
        self.events.pop_front()
    }
    fn send_event(&mut self, _event: NoteEvent<()>) {}
    fn set_latency_samples(&self, _samples: u32) {}
    fn set_current_voice_capacity(&self, _capacity: u32) {}
    fn plugin_api(&self) -> PluginApi {
        PluginApi::Vst3
    }
    fn execute_background(&self, _task: ()) {}
    fn execute_gui(&self, _task: ()) {}
}

#[test]
fn test_vst3_plugin_metadata_and_params() {
    assert_eq!(TonaRackVst3Plugin::NAME, "TonaRack");
    assert_eq!(TonaRackVst3Plugin::VENDOR, "Tona");
    assert_ne!(TonaRackVst3Plugin::AUDIO_IO_LAYOUTS.len(), 0);
    assert_eq!(
        TonaRackVst3Plugin::AUDIO_IO_LAYOUTS[0]
            .main_input_channels
            .map(|v| v.get()),
        Some(2)
    );
    assert_eq!(
        TonaRackVst3Plugin::AUDIO_IO_LAYOUTS[0]
            .main_output_channels
            .map(|v| v.get()),
        Some(2)
    );

    // SAFETY: Setting environment variable for test setup
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "1");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let plugin = TonaRackVst3Plugin::default();
    let params = plugin.params();
    let param_map = params.param_map();
    assert_eq!(param_map.len(), 8);
    let ids: Vec<&str> = param_map.iter().map(|(id, _, _)| id.as_str()).collect();
    for expected in [
        "cutoff", "res", "detune", "drive", "attack", "release", "mix", "gain",
    ] {
        assert!(
            ids.contains(&expected),
            "Expected TonaRackVst3Plugin parameter '{expected}' in {ids:?}"
        );
    }
}

#[test]
fn test_vst3_plugin_headless_audio_process_loop() {
    // SAFETY: Setting environment variable for test setup
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "1");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let mut plugin = TonaRackVst3Plugin::default();

    let layout = TonaRackVst3Plugin::AUDIO_IO_LAYOUTS[0];
    let buffer_config = BufferConfig {
        sample_rate: 44100.0,
        min_buffer_size: None,
        max_buffer_size: 512,
        process_mode: ProcessMode::Realtime,
    };

    let mut init_ctx = MockInitContext;
    let initialized = plugin.initialize(&layout, &buffer_config, &mut init_ctx);
    assert!(
        initialized,
        "TonaRack VST3 plugin should initialize successfully"
    );

    let frames = 128;
    let mut left = vec![0.25f32; frames];
    let mut right = vec![0.25f32; frames];

    let raw_slices: Vec<&mut [f32]> = vec![&mut left[..], &mut right[..]];
    let mut buffer = Buffer::default();
    // SAFETY: raw_slices outlives the buffer process call within this scope
    unsafe {
        buffer.set_slices(frames, |slices| {
            *slices = raw_slices;
        });
    }

    let mut aux = AuxiliaryBuffers {
        inputs: &mut [],
        outputs: &mut [],
    };
    let mut proc_ctx = MockProcessContext {
        transport: PluginTransportLayout::new(44100.0).into_transport(),
        events: std::collections::VecDeque::new(),
    };

    let status = plugin.process(&mut buffer, &mut aux, &mut proc_ctx);
    assert_eq!(status, ProcessStatus::Normal);

    // Verify samples are finite
    for (c, channel) in buffer.as_slice().iter().enumerate() {
        for (i, &s) in channel.iter().enumerate() {
            assert!(
                s.is_finite(),
                "Output sample [{c}][{i}] must be finite, got {s}"
            );
        }
    }
}

#[test]
fn test_vst3_plugin_samplerate_reconfiguration() {
    // SAFETY: Setting environment variable for test setup
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "1");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let mut plugin = TonaRackVst3Plugin::default();
    let layout = TonaRackVst3Plugin::AUDIO_IO_LAYOUTS[0];

    // Reconfigure through 44.1kHz -> 48kHz -> 96kHz
    for &sr in &[44100.0f32, 48000.0f32, 96000.0f32] {
        let buffer_config = BufferConfig {
            sample_rate: sr,
            min_buffer_size: None,
            max_buffer_size: 256,
            process_mode: ProcessMode::Realtime,
        };
        let mut init_ctx = MockInitContext;
        let ok = plugin.initialize(&layout, &buffer_config, &mut init_ctx);
        assert!(ok, "Re-initialization at {sr} Hz should succeed");

        let frames = 64;
        let mut left = vec![0.1f32; frames];
        let mut right = vec![0.1f32; frames];
        let raw_slices: Vec<&mut [f32]> = vec![&mut left[..], &mut right[..]];
        let mut buffer = Buffer::default();
        // SAFETY: raw_slices outlives the buffer process call within this scope
        unsafe {
            buffer.set_slices(frames, |slices| {
                *slices = raw_slices;
            });
        }
        let mut aux = AuxiliaryBuffers {
            inputs: &mut [],
            outputs: &mut [],
        };
        let mut proc_ctx = MockProcessContext {
            transport: PluginTransportLayout::new(sr).into_transport(),
            events: std::collections::VecDeque::new(),
        };

        let status = plugin.process(&mut buffer, &mut aux, &mut proc_ctx);
        assert_eq!(status, ProcessStatus::Normal);
    }
}

#[test]
fn test_vst3_plugin_polyphonic_midi_note_synthesis() {
    // SAFETY: Setting environment variable for test setup
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "1");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let mut plugin = TonaRackVst3Plugin::default();
    let layout = TonaRackVst3Plugin::AUDIO_IO_LAYOUTS[0];
    let buffer_config = BufferConfig {
        sample_rate: 48_000.0,
        min_buffer_size: None,
        max_buffer_size: 512,
        process_mode: ProcessMode::Realtime,
    };
    let mut init_ctx = MockInitContext;
    assert!(plugin.initialize(&layout, &buffer_config, &mut init_ctx));

    let frames = 512;
    let mut left = vec![0.0_f32; frames];
    let mut right = vec![0.0_f32; frames];
    let raw_slices: Vec<&mut [f32]> = vec![&mut left[..], &mut right[..]];
    let mut buffer = Buffer::default();
    // SAFETY: raw_slices outlives the buffer process call within this scope
    unsafe {
        buffer.set_slices(frames, |slices| {
            *slices = raw_slices;
        });
    }
    let mut aux = AuxiliaryBuffers {
        inputs: &mut [],
        outputs: &mut [],
    };

    let mut events = std::collections::VecDeque::new();
    for &note in &[60_u8, 64, 67] {
        events.push_back(NoteEvent::NoteOn {
            timing: 0,
            voice_id: None,
            channel: 0,
            note,
            velocity: 0.9,
        });
    }
    let mut proc_ctx = MockProcessContext {
        transport: PluginTransportLayout::new(48_000.0).into_transport(),
        events,
    };

    let status = plugin.process(&mut buffer, &mut aux, &mut proc_ctx);
    assert_eq!(status, ProcessStatus::Normal);

    let mut peak = 0.0_f32;
    for channel in buffer.as_slice() {
        for &s in channel.iter() {
            assert!(s.is_finite(), "Synthesized VST3 sample must be finite");
            peak = peak.max(s.abs());
        }
    }
    assert!(
        peak > 0.01,
        "Expected non-silent polyphonic audio from TonaRackVst3Plugin on NoteOn triad, got peak={peak}"
    );
}
