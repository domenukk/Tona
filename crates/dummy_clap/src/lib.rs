//! Minimal CLAP plugin for testing.
//!
//! Generates a sine wave and implements the bare-minimum CLAP API
//! surface needed for integration testing of the host pipeline.

use clack_extensions::audio_ports::{
    AudioPortFlags, AudioPortInfo, AudioPortInfoWriter, AudioPortType, PluginAudioPorts,
    PluginAudioPortsImpl,
};
use clack_plugin::{events::spaces::CoreEventSpace, prelude::*};

#[derive(Debug)]
pub struct DummyPlugin;

impl Plugin for DummyPlugin {
    type AudioProcessor<'a> = DummyProcessor;
    type Shared<'a> = ();
    type MainThread<'a> = DummyMainThread;

    fn declare_extensions(builder: &mut PluginExtensions<Self>, _shared: Option<&()>) {
        builder.register::<PluginAudioPorts>();
    }
}

#[derive(Debug)]
pub struct DummyMainThread;
impl PluginMainThread<'_, ()> for DummyMainThread {}

impl PluginAudioPortsImpl for DummyMainThread {
    fn count(&mut self, _is_input: bool) -> u32 {
        1
    }

    fn get(&mut self, index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
        if index == 0 {
            writer.set(&AudioPortInfo {
                id: ClapId::new(if is_input { 1 } else { 2 }),
                name: if is_input { b"in" } else { b"out" },
                channel_count: 1,
                flags: AudioPortFlags::IS_MAIN,
                port_type: Some(AudioPortType::MONO),
                in_place_pair: None,
            });
        }
    }
}

impl DefaultPluginFactory for DummyPlugin {
    fn get_descriptor() -> PluginDescriptor {
        use clack_plugin::plugin::features::{INSTRUMENT, MONO, SYNTHESIZER};
        PluginDescriptor::new("com.example.dummy_clap", "Dummy CLAP").with_features([
            INSTRUMENT,
            SYNTHESIZER,
            MONO,
        ])
    }

    fn new_shared(_host: HostSharedHandle<'_>) -> Result<Self::Shared<'_>, PluginError> {
        Ok(())
    }

    fn new_main_thread<'a>(
        _host: HostMainThreadHandle<'a>,
        _shared: &'a Self::Shared<'a>,
    ) -> Result<Self::MainThread<'a>, PluginError> {
        Ok(DummyMainThread)
    }
}

#[derive(Debug)]
pub struct DummyProcessor {
    pub phase: f32,
    pub frequency: f32,
    pub active: bool,
}

impl<'a> PluginAudioProcessor<'a, (), DummyMainThread> for DummyProcessor {
    fn activate(
        _host: HostAudioProcessorHandle<'a>,
        _main_thread: &mut DummyMainThread,
        _shared: &'a (),
        _audio_config: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        Ok(Self {
            phase: 0.0,
            frequency: 440.0,
            active: true,
        })
    }

    fn process(
        &mut self,
        _process: Process,
        mut audio: Audio,
        events: Events,
    ) -> Result<ProcessStatus, PluginError> {
        for event_batch in events.input.batch() {
            for event in event_batch.events() {
                match event.as_core_event() {
                    Some(CoreEventSpace::NoteOn(note_on)) => {
                        if let Some(&k) = note_on.key().as_specific() {
                            self.frequency = 440.0 * 2.0_f32.powf((f32::from(k) - 69.0) / 12.0);
                            self.active = true;
                        }
                    }
                    Some(CoreEventSpace::NoteOff(_)) => {
                        self.active = false;
                    }
                    _ => {}
                }
            }
        }

        if let Some(mut out) = audio.output_port(0) {
            let channels = out.channels().unwrap();
            let phase_inc = self.frequency / 44100.0;
            for channel in channels.into_f32().unwrap() {
                for sample in channel.iter_mut() {
                    if self.active {
                        *sample = (self.phase * 2.0 * std::f32::consts::PI).sin();
                        self.phase += phase_inc;
                        if self.phase > 1.0 {
                            self.phase -= 1.0;
                        }
                    } else {
                        *sample = 0.0;
                    }
                }
            }
        }
        Ok(ProcessStatus::Continue)
    }
}

clack_export_entry!(SinglePluginEntry<DummyPlugin>);
