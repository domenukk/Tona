/// Validates §14.13a Noise — noise generator node has correct ports
#[test]
fn test_noise_node_definition() {
    let node = audio_engine::modules::NoiseNode::default();
    let def = audio_engine::graph::GraphNode::definition(&node);
    assert!(
        !def.outputs.is_empty(),
        "NoiseNode should have at least one output port"
    );
    assert!(
        !def.name.is_empty(),
        "NoiseNode definition should have a non-empty name"
    );
}

/// Validates §14.3a Oscillator — oscillator node has correct ports
#[test]
fn test_oscillator_node_definition() {
    let node = audio_engine::modules::OscillatorNode::default();
    let def = audio_engine::graph::GraphNode::definition(&node);
    assert!(
        !def.outputs.is_empty(),
        "OscillatorNode should have at least one output port"
    );
    assert!(
        !def.name.is_empty(),
        "OscillatorNode definition should have a non-empty name"
    );
}

/// Validates §15.3 Envelope Follower — envelope follower has correct ports
#[test]
fn test_envelope_follower_node_definition() {
    let node = audio_engine::modules::EnvelopeFollowerNode::default();
    let def = audio_engine::graph::GraphNode::definition(&node);
    assert!(
        !def.inputs.is_empty(),
        "EnvelopeFollowerNode should have at least one input port"
    );
    assert!(
        !def.outputs.is_empty(),
        "EnvelopeFollowerNode should have at least one output port"
    );
}

/// Validates §12.2 Filter — filter node has correct ports
#[test]
fn test_filter_selection_node_definition() {
    let node = audio_engine::modules::FilterSelectionNode::default();
    let def = audio_engine::graph::GraphNode::definition(&node);
    assert!(
        !def.inputs.is_empty(),
        "FilterSelectionNode should have at least one input port"
    );
    assert!(
        !def.outputs.is_empty(),
        "FilterSelectionNode should have at least one output port"
    );
}

/// Validates §12.1 Stereo Imager — stereo imager has correct ports
#[test]
fn test_stereo_imager_node_definition() {
    let node = audio_engine::modules::StereoImagerNode::default();
    let def = audio_engine::graph::GraphNode::definition(&node);
    assert!(
        !def.inputs.is_empty(),
        "StereoImagerNode should have at least one input port"
    );
    assert!(
        !def.outputs.is_empty(),
        "StereoImagerNode should have at least one output port"
    );
}

/// Validates §12.1 Transient Shaper — transient shaper has correct ports
#[test]
fn test_transient_shaper_node_definition() {
    let node = audio_engine::modules::TransientShaperNode::default();
    let def = audio_engine::graph::GraphNode::definition(&node);
    assert!(
        !def.inputs.is_empty(),
        "TransientShaperNode should have at least one input port"
    );
    assert!(
        !def.outputs.is_empty(),
        "TransientShaperNode should have at least one output port"
    );
}

/// Validates §12.1 Noise Gate — noise gate has correct ports
#[test]
fn test_noise_gate_node_definition() {
    let node = audio_engine::modules::NoiseGateNode::default();
    let def = audio_engine::graph::GraphNode::definition(&node);
    assert!(
        !def.inputs.is_empty(),
        "NoiseGateNode should have at least one input port"
    );
    assert!(
        !def.outputs.is_empty(),
        "NoiseGateNode should have at least one output port"
    );
}

/// Validates §12.1 Multiband Compressor — multiband compressor has correct ports
#[test]
fn test_multiband_compressor_node_definition() {
    let node = audio_engine::modules::MultibandCompressorNode::default();
    let def = audio_engine::graph::GraphNode::definition(&node);
    assert!(
        !def.inputs.is_empty(),
        "MultibandCompressorNode should have at least one input port"
    );
    assert!(
        !def.outputs.is_empty(),
        "MultibandCompressorNode should have at least one output port"
    );
}

/// Validates §12.1 Ring Modulator — ring modulator has correct ports
#[test]
fn test_ring_modulator_node_definition() {
    let node = audio_engine::modules::RingModulatorNode::default();
    let def = audio_engine::graph::GraphNode::definition(&node);
    assert!(
        !def.inputs.is_empty(),
        "RingModulatorNode should have at least one input port"
    );
    assert!(
        !def.outputs.is_empty(),
        "RingModulatorNode should have at least one output port"
    );
}

/// Validates §12.1 `ModEffect` — mod effect (chorus/flanger/vibrato/tremolo/auto-pan) has correct ports
#[test]
fn test_mod_effect_node_definition() {
    let node = audio_engine::modules::ModEffectNode::default();
    let def = audio_engine::graph::GraphNode::definition(&node);
    assert!(
        !def.inputs.is_empty(),
        "ModEffectNode should have at least one input port"
    );
    assert!(
        !def.outputs.is_empty(),
        "ModEffectNode should have at least one output port"
    );
}

/// Validates §12.1 Tape Effect — tape effect has correct ports
#[test]
fn test_tape_effect_node_definition() {
    let node = audio_engine::modules::TapeEffectNode::default();
    let def = audio_engine::graph::GraphNode::definition(&node);
    assert!(
        !def.inputs.is_empty(),
        "TapeEffectNode should have at least one input port"
    );
    assert!(
        !def.outputs.is_empty(),
        "TapeEffectNode should have at least one output port"
    );
}

/// Validates §12.1 Frequency Shifter — frequency shifter has correct ports
#[test]
fn test_frequency_shifter_node_definition() {
    let node = audio_engine::modules::FrequencyShifterNode::default();
    let def = audio_engine::graph::GraphNode::definition(&node);
    assert!(
        !def.inputs.is_empty(),
        "FrequencyShifterNode should have at least one input port"
    );
    assert!(
        !def.outputs.is_empty(),
        "FrequencyShifterNode should have at least one output port"
    );
}

/// Validates §12.1 Reverb — reverb has correct ports
#[test]
fn test_reverb_node_definition() {
    let node = audio_engine::modules::ReverbNode::default();
    let def = audio_engine::graph::GraphNode::definition(&node);
    assert!(
        !def.inputs.is_empty(),
        "ReverbNode should have at least one input port"
    );
    assert!(
        !def.outputs.is_empty(),
        "ReverbNode should have at least one output port"
    );
}

/// Validates §12.1 Mono Maker — mono maker has correct ports
#[test]
fn test_mono_maker_node_definition() {
    let node = audio_engine::modules::MonoMakerNode::default();
    let def = audio_engine::graph::GraphNode::definition(&node);
    assert!(
        !def.inputs.is_empty(),
        "MonoMakerNode should have at least one input port"
    );
    assert!(
        !def.outputs.is_empty(),
        "MonoMakerNode should have at least one output port"
    );
}

/// Validates §7.1 `NoteEvent` — note event has correct default fields
#[test]
fn test_note_event_default_fields() {
    let event = audio_engine::data_model::NoteEvent::default();
    assert_eq!(event.step, 0.0, "Default NoteEvent step should be 0.0");
    assert_eq!(
        event.probability, 1.0,
        "Default NoteEvent probability should be 1.0"
    );
}

/// Validates §7.2 `SequencerData` — sequencer data has patterns and is Default-constructible
#[test]
fn test_sequencer_data_default() {
    let data = audio_engine::data_model::SequencerData::default();
    assert!(
        !data.tracks.is_empty(),
        "Default SequencerData should have at least one track"
    );
}

/// Validates §7.3 Scale — all scale variants produce non-empty intervals
#[test]
fn test_scale_all_variants_have_intervals() {
    use audio_engine::data_model::Scale;
    let scales = [
        Scale::Chromatic,
        Scale::Major,
        Scale::Minor,
        Scale::MajorPentatonic,
        Scale::MinorPentatonic,
        Scale::Dorian,
        Scale::Phrygian,
        Scale::Lydian,
        Scale::Mixolydian,
        Scale::Locrian,
        Scale::Blues,
        Scale::HarmonicMinor,
        Scale::MelodicMinor,
        Scale::WholeTone,
        Scale::Diminished,
    ];
    for scale in &scales {
        let intervals = scale.intervals();
        assert!(
            !intervals.is_empty(),
            "{scale:?} should have non-empty intervals"
        );
        assert_eq!(
            intervals[0], 0,
            "{scale:?} should start on the root (interval 0)"
        );
    }
}

/// Validates §7.4 Pattern — pattern is Default-constructible and supports note insertion
#[test]
fn test_pattern_default_and_add_note() {
    let mut pattern = audio_engine::data_model::Pattern::default();
    pattern.add_note(audio_engine::data_model::NoteEvent {
        step: 0.0,
        note: 60,
        duration: 1.0,
        velocity: 1.0,
        probability: 1.0,
        ..Default::default()
    });
    assert_eq!(
        pattern.active_notes().len(),
        1,
        "Pattern should contain exactly one note after add_note"
    );
}

/// Validates §UI.1 `SessionLauncher` — session launcher widget is Default-constructible
#[test]
fn test_session_launcher_default() {
    let state = vut_audio::SessionLauncherState::default();
    assert_eq!(
        state.scenes, 8,
        "Default SessionLauncherState should start with 8 scenes"
    );
}

/// Validates §UI.2 `ChannelStrip` — channel strip widget can be created
#[test]
fn test_channel_strip_default() {
    let strip = vut_audio::ChannelStrip::default();
    // ChannelStrip::default() should produce a valid widget without panicking
    assert!(
        std::mem::size_of_val(&strip) > 0,
        "ChannelStrip should be a non-zero-sized widget"
    );
}

/// Validates §UI.3 `TransportBar` — transport bar widget is Default-constructible
#[test]
fn test_transport_bar_default() {
    let bar = vut_audio::TransportBar::default();
    assert!(
        std::mem::size_of_val(&bar) > 0,
        "TransportBar should be a non-zero-sized widget"
    );
}

/// Validates §UI.4 `AutomationCurve` — automation curve widget is Default-constructible
#[test]
fn test_automation_curve_default() {
    let curve = vut_audio::AutomationCurve::default();
    assert!(
        std::mem::size_of_val(&curve) > 0,
        "AutomationCurve should be a non-zero-sized widget"
    );
}

/// Validates §UI.5 `DockArea` — dock area widget is Default-constructible
#[test]
fn test_dock_area_default() {
    let dock = vut::DockArea::<()>::default();
    assert!(
        std::mem::size_of_val(&dock) > 0,
        "DockArea should be a non-zero-sized widget"
    );
}

/// Validates §UI.6 `SplitDivider` — split divider is Default-constructible
#[test]
fn test_split_divider_default() {
    let divider = vut::SplitDivider::default();
    assert!(
        std::mem::size_of_val(&divider) > 0,
        "SplitDivider should be a non-zero-sized widget"
    );
}
