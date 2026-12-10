//! Concrete C-ABI wrapper dispatch registry for Cranelift-compiled graphs.
//!
//! Each entry carries the exact `#[cfg(...)]` gate used in [`crate::modules`]
//! (and [`crate::modules::sampler`]) so `jit` compiles cleanly under any
//! subset of `aot-exports`, `all_modules`, `super-nodes`, `fundsp-drums`,
//! `vst3`, and `wasmtime`.

use super::concrete_wrapper;
use crate::{AudioBufferPool, DataBatch, GraphNode, ProcessContext};

/// C-ABI function pointer signature for JIT-invoked [`GraphNode`] wrappers.
pub type JitNodeWrapperFn = unsafe extern "C" fn(
    *mut (),
    *mut (),
    *mut DataBatch,
    usize,
    *mut AudioBufferPool,
    *const ProcessContext,
    *mut DataBatch,
);

macro_rules! jit_registry {
    ( $( $(#[$meta:meta])* $node_type:ty ),* $(,)? ) => {
        /// Resolves a monomorphized C-ABI wrapper for a known [`GraphNode`] type.
        ///
        /// Returns `None` for custom or uncompiled node types, allowing the JIT
        /// compiler to fall back to [`super::fallback_wrapper`].
        #[must_use]
        pub fn get_wrapper_for_node(node: &dyn GraphNode) -> Option<JitNodeWrapperFn> {
            let any = node.as_any();
            $(
                $(#[$meta])*
                {
                    if any.is::<$node_type>() {
                        return Some(concrete_wrapper::<$node_type>);
                    }
                }
            )*
            None
        }
    };
}

jit_registry!(
    crate::modules::additive::AdditiveNode,
    crate::modules::amplifier::AmplifierNode,
    crate::modules::arpeggiator::ArpeggiatorNode,
    crate::modules::arranger::ArrangerNode,
    #[cfg(feature = "all_modules")]
    crate::modules::arranger_clock::ArrangerClockNode,
    #[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
    crate::modules::au::AuNode,
    crate::modules::audio_clip::AudioClipNode,
    #[cfg(feature = "all_modules")]
    crate::modules::audio_in::AudioInNode,
    crate::modules::audio_mod_matrix::AudioModMatrixNode,
    #[cfg(feature = "all_modules")]
    crate::modules::audio_to_midi::AudioToMidiNode,
    #[cfg(feature = "all_modules")]
    crate::modules::pitch_lock::PitchLockNode,
    crate::modules::chordifier::ChordifierNode,
    crate::modules::chorus::ChorusNode,
    #[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
    crate::modules::clap_host::ClapNode,
    crate::modules::clip_launcher::ClipLauncherNode,
    #[cfg(feature = "all_modules")]
    crate::modules::comping::CompingNode,
    crate::modules::compressor::CompressorNode,
    #[cfg(feature = "convolution-ir")]
    crate::modules::convolution::ConvolutionNode,
    crate::modules::cue_mix::CueMixNode,
    crate::modules::cv_out::ControlVoltageOutNode,
    #[cfg(feature = "synth-fx")]
    crate::modules::de_esser::DeEsserNode,
    crate::modules::delay::DelayNode,
    #[cfg(feature = "std")]
    crate::modules::disk_writer::DiskWriterNode,
    crate::modules::distortion::DistortionNode,
    crate::modules::dj_deck::DjDeckNode,
    crate::modules::dj_eq::DjEqNode,
    crate::modules::dj_era_match::DjEraMatchNode,
    #[cfg(feature = "all_modules")]
    crate::modules::dj_filter::DjFilterNode,
    crate::modules::dj_freeze::DjFreezeNode,
    crate::modules::dj_fx::DjFxNode,
    #[cfg(feature = "all_modules")]
    crate::modules::dj_mixer::DjMixerNode,
    #[cfg(feature = "all_modules")]
    crate::modules::dj_mixer::DjStemMixerNode,
    #[cfg(feature = "all_modules")]
    crate::modules::dj_remix_deck::DjRemixDeckNode,
    #[cfg(feature = "all_modules")]
    crate::modules::dj_stems::DjStemsNode,
    #[cfg(feature = "all_modules")]
    crate::modules::dj_stems_auto::DjStemsAutoNode,
    crate::modules::dj_timecode::DjTimecodeNode,
    #[cfg(feature = "fundsp-drums")]
    crate::modules::drum_machine::DrumMachineNode,
    #[cfg(feature = "synth-fx")]
    crate::modules::effects_processor::EffectsNode,
    crate::modules::envelope::EnvelopeNode,
    crate::modules::envelope_follower::EnvelopeFollowerNode,
    crate::modules::eq::EqNode,
    crate::modules::euclidean::EuclideanSequencerNode,
    #[cfg(feature = "all_modules")]
    crate::modules::external_hardware_fx::ExternalHardwareFxNode,
    crate::modules::external_midi_source::ExternalMidiSourceNode,
    crate::modules::external_source::ExternalAudioSourceNode,
    crate::modules::filter_selection::FilterSelectionNode,
    crate::modules::flanger::FlangerNode,
    crate::modules::fm::FmSynthNode,
    crate::modules::frequency_shifter::FrequencyShifterNode,
    #[cfg(feature = "all_modules")]
    crate::modules::frozen_track::FrozenTrackNode,
    crate::modules::granular::GranularNode,
    #[cfg(feature = "all_modules")]
    crate::modules::groove::GrooveNode,
    #[cfg(feature = "all_modules")]
    crate::modules::hardware_ping::HardwarePingNode,
    crate::modules::howler::HowlerNode,
    crate::modules::ladder_filter::LadderFilterNode,
    crate::modules::lfo::LfoNode,
    crate::modules::limiter::LimiterNode,
    crate::modules::live_looper::LiveLooperNode,
    #[cfg(all(feature = "std", feature = "all_modules"))]
    crate::modules::lv2::Lv2Node,
    #[cfg(feature = "super-nodes")]
    crate::modules::master_bus::MasterBusNode,
    crate::modules::metering::CorrelationMeterNode,
    crate::modules::metering::LufsMeterNode,
    crate::modules::metering::SpectrumAnalyzerNode,
    crate::modules::metering::TruePeakMeterNode,
    crate::modules::metering::VuMeterNode,
    #[cfg(feature = "all_modules")]
    crate::modules::midi_cc::MidiCCNode,
    crate::modules::midi_output::MidiOutputNode,
    #[cfg(feature = "all_modules")]
    crate::modules::midi_utilities::NoteToFrequencyNode,
    crate::modules::mixer::MixerNode,
    #[cfg(feature = "synth-fx")]
    crate::modules::mod_effect::ModEffectNode,
    crate::modules::mono_maker::MonoMakerNode,
    #[cfg(feature = "synth-fx")]
    crate::modules::mult::MultNode,
    crate::modules::multiband_compressor::MultibandCompressorNode,
    #[cfg(all(feature = "std", feature = "all_modules"))]
    crate::modules::net_dsp::NetworkDspNode,
    #[cfg(feature = "synth-fx")]
    crate::modules::nitro::NitroNode,
    crate::modules::noise::NoiseNode,
    crate::modules::noise_gate::NoiseGateNode,
    crate::modules::oscillator::OscillatorNode,
    crate::modules::output::OutputNode,
    #[cfg(feature = "synth-fx")]
    crate::modules::oversample::OversampleNode,
    crate::modules::performance_fx::PerformanceFxNode,
    crate::modules::phaser::PhaserNode,
    crate::modules::pitch_shifter::PitchShifterNode,
    crate::modules::poly_synth::PolySynthNode,
    #[cfg(feature = "synth-fx")]
    crate::modules::punch::PunchNode,
    crate::modules::random::RandomNode,
    crate::modules::resonator::ResonatorNode,
    crate::modules::reverb::ReverbNode,
    crate::modules::ring_modulator::RingModulatorNode,
    #[cfg(feature = "super-nodes")]
    crate::modules::sampler::node::SamplerNode,
    #[cfg(feature = "all_modules")]
    crate::modules::sampling_recorder::SamplingRecorderNode,
    crate::modules::sequencer::SequencerNode,
    #[cfg(feature = "spatial-3d")]
    crate::modules::spatial::AmbisonicsEncodeNode,
    #[cfg(feature = "spatial-3d")]
    crate::modules::spatial::AtmosNode,
    #[cfg(feature = "spatial-3d")]
    crate::modules::spatial_3d::Spatial3dNode,
    #[cfg(feature = "synth-fx")]
    crate::modules::spectral::SpectralNode,
    crate::modules::stereo_imager::StereoImagerNode,
    crate::modules::synth::SynthNode,
    crate::modules::tape_effect::TapeEffectNode,
    crate::modules::timeline::TimelineNode,
    #[cfg(feature = "synth-fx")]
    crate::modules::track_bus::TrackBusNode,
    crate::modules::transient_shaper::TransientShaperNode,
    #[cfg(feature = "all_modules")]
    crate::modules::tuning_node::TuningNode,
    #[cfg(feature = "all_modules")]
    crate::modules::visualizer::VisualizerNode,
    #[cfg(feature = "all_modules")]
    crate::modules::vocoder::VocoderNode,
    #[cfg(feature = "synth-fx")]
    crate::modules::voice_combiner::VoiceCombinerNode,
    #[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
    crate::modules::vst3::SandboxedVst3Node,
    #[cfg(all(feature = "vst3", feature = "all_modules", not(target_arch = "wasm32")))]
    crate::modules::vst3::Vst3Node,
    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "wasmtime",
        feature = "all_modules"
    ))]
    crate::modules::wasm_dsp::WasmDspNode,
    crate::modules::waveguide::WaveguideNode,
    crate::modules::wavetable::WavetableNode,
    #[cfg(feature = "all_modules")]
    crate::modules::wfs::WavefieldSynthesisNode
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::NodeDefinition;

    #[derive(Debug)]
    struct UnregisteredTestNode;

    impl GraphNode for UnregisteredTestNode {
        crate::impl_graph_node_as_any!();

        fn definition(&self) -> NodeDefinition {
            NodeDefinition::default()
        }

        fn process_buffer(
            &mut self,
            inputs: DataBatch,
            _frames: usize,
            pool: &mut AudioBufferPool,
            _ctx: &ProcessContext,
        ) -> DataBatch {
            inputs.return_to_pool(pool);
            pool.get_data_batch(0)
        }
    }

    #[test]
    fn resolves_core_nodes_without_all_modules() {
        let amp = crate::modules::amplifier::AmplifierNode::default();
        let osc = crate::modules::oscillator::OscillatorNode::default();
        let mixer = crate::modules::mixer::MixerNode::default();
        let custom = UnregisteredTestNode;

        assert!(get_wrapper_for_node(&amp).is_some());
        assert!(get_wrapper_for_node(&osc).is_some());
        assert!(get_wrapper_for_node(&mixer).is_some());
        assert!(get_wrapper_for_node(&custom).is_none());
    }

    #[cfg(feature = "all_modules")]
    #[test]
    fn resolves_all_modules_gated_node() {
        let mult = crate::modules::mult::MultNode::default();
        assert!(get_wrapper_for_node(&mult).is_some());
    }

    #[cfg(feature = "super-nodes")]
    #[test]
    fn resolves_super_nodes_gated_node() {
        let master = crate::modules::master_bus::MasterBusNode::default();
        assert!(get_wrapper_for_node(&master).is_some());
    }
}
