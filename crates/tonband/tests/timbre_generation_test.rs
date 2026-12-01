use tonband::{data_model::synth::Waveform, dsp::timbre_generation::TimbreGenerator};

#[test]
fn test_generate_from_prompt() {
    let params = TimbreGenerator::generate_from_prompt("I want a heavy bass");
    assert_eq!(params.waveform, Waveform::Square); // Bass preset uses Square

    let params = TimbreGenerator::generate_from_prompt("A smooth pad");
    assert_eq!(params.waveform, Waveform::Triangle); // Pad preset uses Triangle
}

#[test]
fn test_generate_from_reference() {
    // Generate a loud signal
    let samples_loud = vec![0.9; 1024];
    let params = TimbreGenerator::generate_from_reference(&samples_loud, 44_100);
    assert_eq!(params.waveform, Waveform::Saw); // Lead preset uses Saw

    // Generate a silent signal
    let samples_silent = vec![0.0; 1024];
    let params = TimbreGenerator::generate_from_reference(&samples_silent, 44_100);
    assert_eq!(params.waveform, Waveform::Triangle); // Pad preset uses Triangle (fallback for soft)
}
