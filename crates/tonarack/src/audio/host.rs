//! In-process stereo audio plugin wrapper node (`MIT OR Apache-2.0`, zero copyleft dependencies).

use audio_engine::graph::{
    DataBatch, DataType, DataValue, GraphNode, NodeDefinition, PortDefinition,
};

use crate::audio::transport_layout::PluginTransportLayout;

const STEREO_CHANNELS: usize = 2;
const INITIAL_BLOCK_FRAMES: usize = 128;

/// Note event forwarded from a `tonband` MIDI input batch to a hosted [`InProcessPlugin`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HostedNoteEvent {
    /// MIDI Note-On message with normalized `[0.0, 1.0]` velocity.
    NoteOn {
        timing: u32,
        channel: u8,
        note: u8,
        velocity: f32,
    },
    /// MIDI Note-Off message.
    NoteOff { timing: u32, channel: u8, note: u8 },
}

/// First-party trait for stereo audio plugins hosted directly as a `tonband` [`GraphNode`].
pub trait InProcessPlugin: Send + Sync + 'static {
    /// Processes `frames` samples of planar stereo audio in `outputs` given `inputs`,
    /// host `transport`, and incoming `events`.
    fn process_block(
        &mut self,
        inputs: &[&[f32]; STEREO_CHANNELS],
        outputs: &mut [&mut [f32]; STEREO_CHANNELS],
        frames: usize,
        transport: &PluginTransportLayout,
        events: &[HostedNoteEvent],
    );

    /// Updates a named parameter on the hosted plugin.
    fn set_named_parameter(&mut self, name: &str, value: &DataValue) {
        bevy::log::warn!("InProcessPlugin::set_named_parameter '{name}' ignored (value={value:?})");
    }
}

fn plugin_host_definition() -> NodeDefinition {
    NodeDefinition {
        name: "InProcessPlugin".into(),
        inputs: vec![
            PortDefinition::new(
                "in",
                vec![DataType::Audio],
                audio_engine::graph::PortType::Mandatory,
                "Audio Input",
            ),
            PortDefinition::new(
                "midi",
                vec![DataType::Midi],
                audio_engine::graph::PortType::Optional,
                "MIDI Input",
            ),
        ],
        outputs: vec![PortDefinition::new(
            "out",
            vec![DataType::Audio],
            audio_engine::graph::PortType::Mandatory,
            "Audio Output",
        )],
    }
}

/// Wraps any [`InProcessPlugin`] as a `TonaRack` [`GraphNode`] with pre-allocated planar buffers.
pub struct InProcessPluginNode<P: InProcessPlugin> {
    /// Hosted plugin instance.
    pub plugin: P,
    /// Host transport snapshot synchronized each block.
    pub transport: PluginTransportLayout,
    /// Sample rate in Hz.
    pub sample_rate: f32,
    input_left: Vec<f32>,
    input_right: Vec<f32>,
    output_left: Vec<f32>,
    output_right: Vec<f32>,
    events: Vec<HostedNoteEvent>,
}

impl<P: InProcessPlugin> std::fmt::Debug for InProcessPluginNode<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InProcessPluginNode")
            .field("sample_rate", &self.sample_rate)
            .finish_non_exhaustive()
    }
}

impl<P: InProcessPlugin> InProcessPluginNode<P> {
    /// Creates a new wrapper node for `plugin` with pre-allocated stereo scratch storage.
    #[must_use]
    pub fn new(plugin: P) -> Self {
        let sample_rate = audio_engine::constants::DEFAULT_SAMPLE_RATE;
        Self {
            plugin,
            transport: PluginTransportLayout::new(sample_rate),
            sample_rate,
            input_left: vec![0.0; INITIAL_BLOCK_FRAMES],
            input_right: vec![0.0; INITIAL_BLOCK_FRAMES],
            output_left: vec![0.0; INITIAL_BLOCK_FRAMES],
            output_right: vec![0.0; INITIAL_BLOCK_FRAMES],
            events: Vec::with_capacity(64),
        }
    }

    fn ensure_capacity(&mut self, frames: usize) {
        if self.input_left.len() < frames {
            self.input_left.resize(frames, 0.0);
            self.input_right.resize(frames, 0.0);
            self.output_left.resize(frames, 0.0);
            self.output_right.resize(frames, 0.0);
        }
    }

    fn collect_midi_events(&mut self, inputs: &DataBatch) {
        self.events.clear();
        for val in inputs.iter() {
            if let DataValue::Midi(midi_events) = val {
                for timed in midi_events.iter() {
                    match timed.event {
                        crate::core::data_model::MidiEvent::NoteOn {
                            channel,
                            note,
                            velocity,
                        } => self.events.push(HostedNoteEvent::NoteOn {
                            timing: timed.timing,
                            channel,
                            note,
                            velocity,
                        }),
                        crate::core::data_model::MidiEvent::NoteOff { channel, note, .. } => {
                            self.events.push(HostedNoteEvent::NoteOff {
                                timing: timed.timing,
                                channel,
                                note,
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

impl<P: InProcessPlugin> GraphNode for InProcessPluginNode<P> {
    audio_engine::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        plugin_host_definition()
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        self.plugin.set_named_parameter(name, &value);
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut audio_engine::graph::AudioBufferPool,
        context: &audio_engine::graph::ProcessContext,
    ) -> DataBatch {
        self.ensure_capacity(frames);

        if context.budget_exceeded_with_headroom(0.1) {
            self.events.clear();
            let buf = match inputs.pop() {
                Some(DataValue::Audio(mut existing)) => {
                    if existing.frames() < frames || existing.channels() < STEREO_CHANNELS {
                        existing.resize(frames, STEREO_CHANNELS, 0.0);
                    }
                    existing
                }
                _ => pool.get_audio_buffer(frames, STEREO_CHANNELS),
            };
            inputs.clear(pool);
            inputs.push(DataValue::Audio(buf));
            return inputs;
        }

        if let Some(DataValue::Audio(in_buf)) = inputs.first_mut() {
            if in_buf.channels() < STEREO_CHANNELS {
                in_buf.resize(frames, STEREO_CHANNELS, 0.0);
            }
            let raw = in_buf.as_raw();
            for i in 0..frames {
                if let (Some(&l), Some(&r)) = (raw.get(i * 2), raw.get(i * 2 + 1)) {
                    self.input_left[i] = l;
                    self.input_right[i] = r;
                }
            }
        } else {
            self.input_left[..frames].fill(0.0);
            self.input_right[..frames].fill(0.0);
        }

        self.output_left[..frames].copy_from_slice(&self.input_left[..frames]);
        self.output_right[..frames].copy_from_slice(&self.input_right[..frames]);
        self.transport
            .sync_from_engine(context.transport.playing, context.transport.bpm);
        self.collect_midi_events(&inputs);

        let in_slices: [&[f32]; STEREO_CHANNELS] =
            [&self.input_left[..frames], &self.input_right[..frames]];
        let mut out_slices: [&mut [f32]; STEREO_CHANNELS] = [
            &mut self.output_left[..frames],
            &mut self.output_right[..frames],
        ];
        self.plugin.process_block(
            &in_slices,
            &mut out_slices,
            frames,
            &self.transport,
            &self.events,
        );
        self.events.clear();

        let mut out_interleaved = pool.get_audio_buffer(frames, STEREO_CHANNELS);
        let raw_out = out_interleaved.as_raw_mut();
        for i in 0..frames {
            if i * 2 + 1 < raw_out.len() {
                raw_out[i * 2] = self.output_left[i];
                raw_out[i * 2 + 1] = self.output_right[i];
            }
        }
        inputs.clear(pool);
        inputs.push(DataValue::Audio(out_interleaved));
        inputs
    }
}
