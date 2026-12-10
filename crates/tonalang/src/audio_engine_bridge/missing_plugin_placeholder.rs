//! Runtime placeholder node for unavailable native plugins (`Vst3`/`Clap`/`AudioUnit`).
//!
//! Matches the canonical plugin port layout (`audio_in`, `param_mod_in`, `param_mod_id`, `midi`
//! -> `audio_out`, `aux_out_1..4`) without spawning any plugin daemon or probing disk. Used under
//! `MissingPolicy::Ignore` (all platforms) and for inline effect bypass under
//! `MissingPolicy::Replace` on hosts without native plugin nodes (`wasm32` / server sandbox).

use alloc::{string::String, vec};

use audio_engine::graph::{
    AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition, PortDefinition,
    PortType, ProcessContext,
};

const PORT_AUDIO_IN: &str = "audio_in";
const PORT_PARAM_MOD_IN: &str = "param_mod_in";
const PORT_PARAM_MOD_ID: &str = "param_mod_id";
const PORT_MIDI: &str = "midi";
const PORT_AUDIO_OUT: &str = "audio_out";
const AUX_OUT_PORTS: [&str; 4] = ["aux_out_1", "aux_out_2", "aux_out_3", "aux_out_4"];

/// How an unavailable native plugin node processes incoming signals at runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingPluginPlaceholderMode {
    /// Drop all incoming MIDI and audio signals and emit pure silence (`--missing=ignore`).
    Silence,
    /// Pass `audio_in` through dry untouched and drop MIDI (`--missing=replace` on an effect).
    Bypass,
}

/// Zero-dependency `GraphNode` placeholder preserving canonical plugin port names and indices.
#[derive(Debug, Clone)]
pub struct MissingPluginPlaceholderNode {
    module_name: String,
    mode: MissingPluginPlaceholderMode,
}

impl MissingPluginPlaceholderNode {
    /// Creates a placeholder node presenting `module_name` with the requested signal behavior.
    #[must_use]
    pub fn new(module_name: impl Into<String>, mode: MissingPluginPlaceholderMode) -> Self {
        Self {
            module_name: module_name.into(),
            mode,
        }
    }
}

impl GraphNode for MissingPluginPlaceholderNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }

    fn can_cluster(&self) -> bool {
        false
    }

    fn definition(&self) -> NodeDefinition {
        let mut outputs = vec![PortDefinition::new(
            PORT_AUDIO_OUT,
            vec![DataType::Audio],
            PortType::Mandatory,
            "Main Audio Output",
        )];
        for aux_name in AUX_OUT_PORTS {
            outputs.push(PortDefinition::new(
                aux_name,
                vec![DataType::Audio],
                PortType::Optional,
                "Auxiliary Output Bus",
            ));
        }
        NodeDefinition {
            name: self.module_name.clone(),
            inputs: vec![
                PortDefinition::new(
                    PORT_AUDIO_IN,
                    vec![DataType::Audio],
                    PortType::Mandatory,
                    "Audio Input",
                ),
                PortDefinition::new(
                    PORT_PARAM_MOD_IN,
                    vec![DataType::Audio],
                    PortType::Optional,
                    "Audio-rate modulation input",
                ),
                PortDefinition::new(
                    PORT_PARAM_MOD_ID,
                    vec![DataType::Control],
                    PortType::Optional,
                    "ID of the plugin parameter to modulate",
                ),
                PortDefinition::new(
                    PORT_MIDI,
                    vec![DataType::Midi],
                    PortType::Optional,
                    "MIDI event input for hosted plugin instruments",
                ),
            ],
            outputs,
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        while inputs.len() > 1 {
            if let Some(extra) = inputs.pop() {
                extra.recycle(pool);
            }
        }
        let channels = ctx.channels.max(1);
        let out_buf = match (self.mode, inputs.pop()) {
            (MissingPluginPlaceholderMode::Bypass, Some(DataValue::Audio(mut audio))) => {
                if audio.frames() != frames {
                    let ch = audio.channels.max(1);
                    audio.resize(frames, ch, 0.0);
                }
                audio
            }
            (_, Some(other)) => {
                other.recycle(pool);
                pool.get_audio_buffer_zeroed(frames, channels)
            }
            (_, None) => pool.get_audio_buffer_zeroed(frames, channels),
        };
        inputs.push(DataValue::Audio(out_buf));
        for _ in AUX_OUT_PORTS {
            inputs.push(DataValue::None);
        }
        inputs
    }

    fn set_parameter(&mut self, _name: &str, _value: DataValue) {}

    fn reset(&mut self) {}
}
