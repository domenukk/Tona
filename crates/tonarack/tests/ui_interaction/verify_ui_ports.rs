use bevy::prelude::*;
#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "std"
))]
use tonarack::modules::clap_host::ClapHostModule;
#[cfg(feature = "std")]
use tonarack::modules::disk_writer::DiskWriterModule;
#[cfg(feature = "super-nodes")]
use tonarack::modules::sampler::SamplerModule;
#[cfg(all(not(target_arch = "wasm32"), feature = "wasm-plugins"))]
use tonarack::modules::wasm_dsp::WasmDspModule;
use tonarack::{
    core::module::TonaRackModule,
    modules::{
        additive::AdditiveModule, amplifier::AmplifierModule, arpeggiator::ArpeggiatorModule,
        arranger::ArrangerModule, audio_in::AudioInModule, audio_to_midi::AudioToMidiModule,
        clip_launcher::ClipLauncherModule, compressor::CompressorModule,
        convolution::ConvolutionModule, cv_out::CvOutModule, delay::DelayModule,
        distortion::DistortionModule, drum_machine::DrumMachineModule, effects::EffectsModule,
        envelope::EnvelopeModule, envelope_follower::EnvelopeFollowerModule, eq::EqModule,
        fm::FmSynthModule, granular::GranularModule, keyboard_input::KeyboardInputModule,
        ladder_filter::LadderFilterModule, lfo::LfoModule, limiter::LimiterModule,
        master_bus::MasterBusModule, metering::MeteringModule, midi_cc::MidiCCModule,
        midi_input::MidiInputModule, midi_output::MidiOutputModule,
        midi_utilities::NoteToFrequencyModule, mixer::MixerModule, mod_effect::ModEffectModule,
        mult::MultModule, noise::NoiseModule, noise_gate::NoiseGateModule,
        oscillator::OscillatorModule, output::OutputModule, oversample::OversampleModule,
        performance_fx::PerformanceFxModule, phaser::PhaserModule, poly_synth::PolySynthModule,
        random::RandomModule, reverb::ReverbModule, sampling_recorder::SamplingRecorderModule,
        stereo_imager::StereoImagerModule, synth::SynthModule, tonalang::TonalangModule,
        track_bus::TrackBusModule, transient_shaper::TransientShaperModule,
        tuning_node::TuningNodeModule, universal_sequencer::UniversalSequencerModule,
        visualizer::VisualizerModule, voice_combiner::VoiceCombinerModule,
        wavetable::WavetableModule,
    },
};

fn all_modules_to_verify() -> Vec<Box<dyn TonaRackModule>> {
    vec![
        Box::new(AdditiveModule),
        Box::new(AmplifierModule),
        Box::new(ArpeggiatorModule),
        Box::new(ArrangerModule),
        Box::new(AudioInModule),
        Box::new(AudioToMidiModule),
        #[cfg(all(
            not(any(target_arch = "wasm32", target_os = "android")),
            feature = "std"
        ))]
        Box::new(ClapHostModule),
        Box::new(ClipLauncherModule),
        Box::new(CompressorModule),
        Box::new(ConvolutionModule),
        Box::new(CvOutModule),
        Box::new(DelayModule),
        #[cfg(feature = "std")]
        Box::new(DiskWriterModule),
        Box::new(DistortionModule),
        Box::new(DrumMachineModule),
        Box::new(EffectsModule),
        Box::new(EnvelopeModule),
        Box::new(EnvelopeFollowerModule),
        Box::new(EqModule),
        Box::new(FmSynthModule),
        Box::new(GranularModule),
        Box::new(KeyboardInputModule),
        Box::new(LadderFilterModule),
        Box::new(LfoModule),
        Box::new(LimiterModule),
        Box::new(MasterBusModule),
        Box::new(MeteringModule),
        Box::new(MidiCCModule),
        Box::new(MidiInputModule),
        Box::new(MidiOutputModule),
        Box::new(MixerModule),
        Box::new(ModEffectModule),
        Box::new(MultModule),
        Box::new(NoiseModule),
        Box::new(NoiseGateModule),
        Box::new(NoteToFrequencyModule),
        Box::new(OscillatorModule),
        Box::new(OutputModule),
        Box::new(OversampleModule),
        Box::new(PerformanceFxModule),
        Box::new(PhaserModule),
        Box::new(PolySynthModule::default()),
        Box::new(RandomModule),
        Box::new(ReverbModule),
        #[cfg(feature = "super-nodes")]
        Box::new(SamplerModule::default()),
        Box::new(SamplingRecorderModule),
        Box::new(StereoImagerModule),
        Box::new(SynthModule::default()),
        Box::new(TrackBusModule),
        Box::new(TransientShaperModule),
        Box::new(TuningNodeModule::default()),
        Box::new(UniversalSequencerModule),
        Box::new(TonalangModule),
        Box::new(VisualizerModule),
        Box::new(VoiceCombinerModule),
        #[cfg(all(not(target_arch = "wasm32"), feature = "wasm-plugins"))]
        Box::new(WasmDspModule),
        Box::new(WavetableModule),
    ]
}

#[test]
fn verify_all_modules_expose_defined_ports() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.init_asset::<Font>();

    for module in all_modules_to_verify() {
        println!("Checking module: {}", module.name());

        let mut commands = app.world_mut().commands();
        let entity = commands
            .spawn((
                Node::default(),
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .id();

        module.build_ui(&mut commands, entity);

        let node_instance = module.spawn_audio_node();
        tonarack::ui::auto_builder::build_automatic_ui_ports_only(
            &mut commands,
            entity,
            node_instance.as_ref(),
        );

        app.update();

        let definition = node_instance.definition();
        let world = app.world();
        let children = world
            .get::<Children>(entity)
            .map_or_else(Vec::new, |c| c.to_vec());

        let mut found_inputs = std::collections::HashSet::new();
        let mut found_outputs = std::collections::HashSet::new();
        collect_ports(world, &children, &mut found_inputs, &mut found_outputs);

        for input_def in definition.inputs {
            assert!(
                found_inputs.contains(&input_def.name),
                "Module '{}' missing UI Input Port: '{}'",
                module.name(),
                input_def.name
            );
        }

        for output_def in definition.outputs {
            assert!(
                found_outputs.contains(&output_def.name),
                "Module '{}' missing UI Output Port: '{}'",
                module.name(),
                output_def.name
            );
        }
    }
}

fn collect_ports(
    world: &World,
    entities: &[Entity],
    inputs: &mut std::collections::HashSet<String>,
    outputs: &mut std::collections::HashSet<String>,
) {
    for &e in entities {
        if let Some(port) = world.get::<tonarack::modules::core::InputPort>(e) {
            inputs.insert(port.name.clone());
        }
        if let Some(port) = world.get::<tonarack::modules::core::OutputPort>(e) {
            outputs.insert(port.name.clone());
        }

        if let Some(children) = world.get::<Children>(e) {
            collect_ports(world, children, inputs, outputs);
        }
    }
}
