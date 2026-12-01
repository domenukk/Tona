use std::marker::PhantomData;

use audio_engine::graph::{DataType, GraphNode, NodeDefinition, PortDefinition};
use bevy::prelude::*;

/// Returns the shared `NodeDefinition` for `NihWrapperNode`, used by both
/// native and wasm implementations.
fn nih_wrapper_definition() -> NodeDefinition {
    NodeDefinition {
        name: "NihWrapper".into(),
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

#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "nih-plug"
))]
mod native {
    use bevy::log::warn;
    use nih_plug::prelude::{
        AuxiliaryBuffers, Buffer, NoteEvent, Plugin as NihPlugin, PluginApi, ProcessContext,
        Transport,
    };

    use super::{GraphNode, NodeDefinition, PhantomData, Vec};
    use crate::audio::transport_layout::PluginTransportLayout;

    /// A wrapper for hosting NIH-Plug plugins as Tona `GraphNodes`.
    pub struct NihWrapperNode<P: NihPlugin> {
        /// The plugin instance.
        pub plugin: P,
        /// The process context.
        pub context: TonaRackProcessContext<P>,
        /// Sample rate.
        pub sample_rate: f32,
        marker: PhantomData<P>,

        /// Internal storage for de-interleaving inputs (2 channels).
        pub input_storage: Vec<Vec<f32>>,
        /// Internal storage for de-interleaving outputs (2 channels).
        pub output_storage: Vec<Vec<f32>>,
    }

    impl<P: NihPlugin> NihWrapperNode<P> {
        /// Creates a new wrapper for the given plugin instance.
        pub fn new(plugin: P) -> Self {
            let sample_rate = audio_engine::constants::DEFAULT_SAMPLE_RATE;
            let transport: Transport = PluginTransportLayout::new(sample_rate).into_transport();
            let context = TonaRackProcessContext::new(transport);
            Self {
                plugin,
                context,
                sample_rate,
                marker: PhantomData,
                // Default to Stereo (2 channels) as per definition
                input_storage: vec![vec![0.0; 128]; 2],
                output_storage: vec![vec![0.0; 128]; 2],
            }
        }
    }

    // SAFETY: NihWrapperNode is Send if the underlying NihPlugin is Send.
    // NIH-Plug plugins are required to be Send to be hosted.
    unsafe impl<P: NihPlugin + Send> Send for NihWrapperNode<P> {}
    // SAFETY: NihWrapperNode is Sync if the underlying NihPlugin is Sync.
    // NIH-Plug plugins are required to be Sync to be hosted.
    unsafe impl<P: NihPlugin + Sync> Sync for NihWrapperNode<P> {}

    impl<P: NihPlugin> std::fmt::Debug for NihWrapperNode<P> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("NihWrapperNode")
                .field("sample_rate", &self.sample_rate)
                .finish_non_exhaustive()
        }
    }

    impl<P: NihPlugin + Send + Sync> GraphNode for NihWrapperNode<P> {
        audio_engine::impl_graph_node_as_any!();

        fn definition(&self) -> NodeDefinition {
            super::nih_wrapper_definition()
        }

        fn set_parameter(&mut self, name: &str, _: audio_engine::graph::DataValue) {
            // Parameter forwarding by string name is complex with generic NIH-Plug types.
            // For now, we log that it's not supported rather than silently failing.
            warn!(
                "NihWrapperNode::set_parameter '{}' not implemented (requires parameter mapping)",
                name
            );
        }

        fn process_buffer(
            &mut self,
            mut inputs: audio_engine::graph::DataBatch,
            frames: usize,
            pool: &mut audio_engine::graph::AudioBufferPool,
            context: &audio_engine::graph::ProcessContext,
        ) -> audio_engine::graph::DataBatch {
            use audio_engine::graph::DataValue;

            Self::ensure_storage_size(&mut self.input_storage, frames);

            if context.budget_exceeded_with_headroom(0.1) {
                return Self::handle_budget_bypass(&mut self.context, inputs, frames, pool);
            }

            Self::ensure_storage_size(&mut self.output_storage, frames);
            Self::deinterleave_input(&mut inputs, &mut self.input_storage, frames);
            self.output_storage[0][..frames].copy_from_slice(&self.input_storage[0][..frames]);
            self.output_storage[1][..frames].copy_from_slice(&self.input_storage[1][..frames]);

            Self::sync_transport(&mut self.context, context);
            Self::forward_midi_events(&mut self.context, &inputs);
            Self::call_plugin_process(
                &mut self.plugin,
                &mut self.output_storage,
                &mut self.context,
                frames,
            );
            self.context.events.clear();

            let out_interleaved = Self::interleave_output(&self.output_storage, frames, pool);
            inputs.clear(pool);
            inputs.push(DataValue::Audio(out_interleaved));
            inputs
        }
    }

    impl<P: NihPlugin> NihWrapperNode<P> {
        fn ensure_storage_size(storage: &mut [Vec<f32>], frames: usize) {
            for buf in storage.iter_mut() {
                if buf.len() < frames {
                    buf.resize(frames, 0.0);
                }
            }
        }

        fn handle_budget_bypass(
            context: &mut TonaRackProcessContext<P>,
            mut inputs: audio_engine::graph::DataBatch,
            frames: usize,
            pool: &mut audio_engine::graph::AudioBufferPool,
        ) -> audio_engine::graph::DataBatch {
            use audio_engine::graph::DataValue;
            context.events.clear();

            if let Some(DataValue::Audio(mut buf)) = inputs.pop() {
                if buf.frames() < frames || buf.channels() < 2 {
                    buf.resize(frames, 2, 0.0);
                }
                inputs.clear(pool);
                inputs.push(DataValue::Audio(buf));
                return inputs;
            }

            let buf = pool.get_audio_buffer(frames, 2);
            inputs.clear(pool);
            inputs.push(DataValue::Audio(buf));
            inputs
        }

        fn deinterleave_input(
            inputs: &mut audio_engine::graph::DataBatch,
            storage: &mut [Vec<f32>],
            frames: usize,
        ) {
            use audio_engine::graph::DataValue;
            if let Some(DataValue::Audio(in_buf)) = inputs.first_mut() {
                if in_buf.channels() < 2 {
                    in_buf.resize(frames, 2, 0.0);
                }
                let raw = in_buf.as_raw();
                for i in 0..frames {
                    if i * 2 + 1 < raw.len() {
                        storage[0][i] = raw[i * 2];
                        storage[1][i] = raw[i * 2 + 1];
                    }
                }
            } else {
                storage[0][..frames].fill(0.0);
                storage[1][..frames].fill(0.0);
            }
        }

        fn sync_transport(
            ctx: &mut TonaRackProcessContext<P>,
            process_ctx: &audio_engine::graph::ProcessContext,
        ) {
            ctx.transport.playing = process_ctx.transport.playing;
            if process_ctx.transport.bpm > 0.0 {
                ctx.transport.tempo = Some(f64::from(process_ctx.transport.bpm));
            } else {
                ctx.transport.tempo = None;
            }
        }

        fn forward_midi_events(
            ctx: &mut TonaRackProcessContext<P>,
            inputs: &audio_engine::graph::DataBatch,
        ) {
            use audio_engine::graph::DataValue;
            for val in inputs.iter() {
                if let DataValue::Midi(events) = val {
                    for timed in events.iter() {
                        match timed.event {
                            crate::core::data_model::MidiEvent::NoteOn {
                                channel,
                                note,
                                velocity,
                            } => {
                                ctx.events.push_back(NoteEvent::NoteOn {
                                    timing: timed.timing,
                                    voice_id: None,
                                    channel,
                                    note,
                                    velocity,
                                });
                            }
                            crate::core::data_model::MidiEvent::NoteOff {
                                channel, note, ..
                            } => {
                                ctx.events.push_back(NoteEvent::NoteOff {
                                    timing: timed.timing,
                                    voice_id: None,
                                    channel,
                                    note,
                                    velocity: 0.0,
                                });
                            }
                            _ => {}
                        }
                    }
                }
            }
        }

        fn call_plugin_process(
            plugin: &mut P,
            output_storage: &mut [Vec<f32>],
            ctx: &mut TonaRackProcessContext<P>,
            frames: usize,
        ) {
            const CHANNELS: usize = 2;
            let mut raw_out_slices: Vec<&mut [f32]> = Vec::with_capacity(CHANNELS);
            for buf in output_storage.iter_mut() {
                raw_out_slices.push(&mut buf[0..frames]);
            }

            let mut buffer = Buffer::default();
            // SAFETY: buffer.set_slices is valid because raw_out_slices live long enough for the closure duration.
            unsafe {
                buffer.set_slices(frames, |slices| {
                    *slices = raw_out_slices;
                });
            }

            let mut aux = AuxiliaryBuffers {
                inputs: &mut [],
                outputs: &mut [],
            };

            plugin.process(&mut buffer, &mut aux, ctx);
        }

        fn interleave_output(
            output_storage: &[Vec<f32>],
            frames: usize,
            pool: &mut audio_engine::graph::AudioBufferPool,
        ) -> audio_engine::graph::AudioBuffer {
            let mut out_interleaved = pool.get_audio_buffer(frames, 2);
            let raw_out = out_interleaved.as_raw_mut();
            for i in 0..frames {
                if i * 2 + 1 < raw_out.len() {
                    raw_out[i * 2] = output_storage[0][i];
                    raw_out[i * 2 + 1] = output_storage[1][i];
                }
            }
            out_interleaved
        }
    }

    #[derive(Debug)]
    /// Context passed to the plugin during processing.
    pub struct TonaRackProcessContext<P: NihPlugin> {
        events: std::collections::VecDeque<NoteEvent<P::SysExMessage>>,
        transport: Transport,
        marker: PhantomData<P>,
    }

    impl<P: NihPlugin> TonaRackProcessContext<P> {
        /// Creates a new `TonaRackProcessContext` with the given transport.
        #[must_use]
        pub const fn new(transport: Transport) -> Self {
            Self {
                events: std::collections::VecDeque::new(),
                transport,
                marker: PhantomData,
            }
        }
    }

    impl<P: NihPlugin> ProcessContext<P> for TonaRackProcessContext<P> {
        fn transport(&self) -> &Transport {
            &self.transport
        }
        fn next_event(&mut self) -> Option<NoteEvent<P::SysExMessage>> {
            self.events.pop_front()
        }
        fn send_event(&mut self, _: NoteEvent<P::SysExMessage>) {}
        fn set_latency_samples(&self, _: u32) {}
        fn plugin_api(&self) -> PluginApi {
            PluginApi::Standalone
        }
        fn execute_background(&self, _: <P as NihPlugin>::BackgroundTask) {}
        fn execute_gui(&self, _: <P as NihPlugin>::BackgroundTask) {}
        fn set_current_voice_capacity(&self, _: u32) {}
    }
}

#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "nih-plug"
))]
pub use native::*;

#[cfg(any(
    target_arch = "wasm32",
    target_os = "android",
    not(feature = "nih-plug")
))]
mod wasm {
    use bevy::prelude::Entity;

    use super::{GraphNode, NodeDefinition, PhantomData, Plugin};
    // Actually GraphNode is brought in.

    // Manual Debug impl
    pub struct NihWrapperNode<P: Plugin> {
        p: PhantomData<P>,
    }

    impl<P: Plugin> std::fmt::Debug for NihWrapperNode<P> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("NihWrapperNode").finish()
        }
    }

    impl<P: Plugin> NihWrapperNode<P> {
        /// Creates a new Stub `NihWrapperNode`.
        pub fn new(_: Entity) -> Self {
            Self { p: PhantomData }
        }
    }

    impl<P: Plugin> GraphNode for NihWrapperNode<P> {
        audio_engine::impl_graph_node_as_any!();

        fn definition(&self) -> NodeDefinition {
            super::nih_wrapper_definition()
        }
        fn process_buffer(
            &mut self,
            mut inputs: audio_engine::graph::DataBatch,
            _: usize,
            pool: &mut audio_engine::graph::AudioBufferPool,
            _: &audio_engine::graph::ProcessContext,
        ) -> audio_engine::graph::DataBatch {
            inputs.clear(pool);
            inputs
        }
    }
}

#[cfg(any(
    target_arch = "wasm32",
    target_os = "android",
    not(feature = "nih-plug")
))]
pub use wasm::*;
