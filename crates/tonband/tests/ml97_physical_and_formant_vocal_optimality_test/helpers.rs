//! Shared DSP measurement and engine-render helpers for the `ML.97` integration suite.

use std::sync::Arc;

use tonband::{
    buffer_pool::PooledBuffer,
    dsp::vocal_synth::{
        SungSyllableNote, VoicePreset, VoiceSynthConfig, VoiceSynthModel, synthesize_sung_phrase,
    },
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
    modules::{
        additive::AdditiveNode,
        granular::GranularNode,
        modal_synth::{Material, ModalSynthNode},
        waveguide::WaveguideNode,
        wavetable::WavetableNode,
    },
};

pub const MAX_INLINE_NODE_BYTES: usize = 1_024;
pub const SAMPLE_RATES: [f32; 3] = [44_100.0, 48_000.0, 96_000.0];
pub const VOCAL_SR: f32 = 48_000.0;
pub const BLOCK_FRAMES: usize = 256;
pub const STEREO_CHANNELS: usize = 2;
pub const MONO_CHANNELS: usize = 1;
const MIDI_A4: f64 = 69.0;
const A4_HZ: f64 = 440.0;
const SEMITONES_PER_OCT: f64 = 12.0;
const CENTS_PER_OCT: f64 = 1_200.0;
pub const MAX_SYNTH_PITCH_ERR_CENTS: f64 = 3.0;
pub const MAX_VOCAL_PITCH_ERR_CENTS: f32 = 15.0;
pub const MAX_CHOIR_LR_DIFF_DB: f64 = 0.50;
pub const MAX_SR_GAIN_SPREAD_DB: f64 = 2.0;
pub const EPS_POWER: f64 = 1.0e-18;
pub const CHORD_C3_G3_C4_E4: [u8; 4] = [48, 55, 60, 64];
pub const TEN_STEAL_NOTES: [u8; 10] = [48, 52, 55, 59, 60, 64, 67, 71, 72, 76];
pub const PITCH_SWEEP_NOTES: [u8; 5] = [36, 48, 60, 72, 84];
pub const SOLO_VOICES: [VoicePreset; 5] = [
    VoicePreset::Nova,
    VoicePreset::Shimmer,
    VoicePreset::Echo,
    VoicePreset::Fable,
    VoicePreset::Onyx,
];

#[must_use]
pub const fn note_on_ev(timing: u32, channel: u8, note: u8, velocity: f32) -> TimedMidiEvent {
    TimedMidiEvent {
        timing,
        event: MidiEvent::NoteOn {
            channel,
            note,
            velocity,
        },
    }
}

#[must_use]
pub const fn note_off_ev(timing: u32, channel: u8, note: u8) -> TimedMidiEvent {
    TimedMidiEvent {
        timing,
        event: MidiEvent::NoteOff {
            channel,
            note,
            velocity: 0.0,
        },
    }
}

#[must_use]
pub const fn cc_ev(timing: u32, channel: u8, controller: u8) -> TimedMidiEvent {
    TimedMidiEvent {
        timing,
        event: MidiEvent::ControlChange {
            channel,
            controller,
            value: 0.0,
        },
    }
}

#[must_use]
pub fn midi_hz(note: u8) -> f64 {
    A4_HZ * ((f64::from(note) - MIDI_A4) / SEMITONES_PER_OCT).exp2()
}

#[must_use]
pub fn rms_f64(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt()
}

#[must_use]
pub fn peak_f32(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0_f32, |a, s| a.max(s.abs()))
}

#[must_use]
pub fn goertzel_hann_power(samples: &[f32], target_hz: f64, sr: f32) -> f64 {
    let n = samples.len();
    if n < 8 {
        return EPS_POWER;
    }
    let omega = core::f64::consts::TAU * target_hz / f64::from(sr);
    let (mut re, mut im) = (0.0_f64, 0.0_f64);
    let inv_n = core::f64::consts::TAU / (n as f64);
    for (k, &s) in samples.iter().enumerate() {
        let win = 0.5 - 0.5 * (inv_n * (k as f64)).cos();
        let x = f64::from(s) * win;
        let ang = omega * (k as f64);
        re += x * ang.cos();
        im -= x * ang.sin();
    }
    ((re * re + im * im) / ((n as f64) * (n as f64))).max(EPS_POWER)
}

#[must_use]
pub fn band_power_db(samples: &[f32], f_lo: f64, f_hi: f64, steps: usize, sr: f32) -> f64 {
    let mut sum = 0.0_f64;
    let denom = steps.saturating_sub(1).max(1) as f64;
    for i in 0..steps {
        let f = f_lo + (f_hi - f_lo) * (i as f64) / denom;
        sum += goertzel_hann_power(samples, f, sr);
    }
    10.0 * (sum / (steps.max(1) as f64)).max(EPS_POWER).log10()
}

#[must_use]
pub fn band_centroid_hz(samples: &[f32], f_lo: f64, f_hi: f64, steps: usize, sr: f32) -> f64 {
    let (mut num, mut den) = (0.0_f64, 0.0_f64);
    let denom = steps.saturating_sub(1).max(1) as f64;
    for i in 0..steps {
        let f = f_lo + (f_hi - f_lo) * (i as f64) / denom;
        let p = goertzel_hann_power(samples, f, sr);
        num += f * p;
        den += p;
    }
    num / den.max(EPS_POWER)
}

#[must_use]
pub fn fine_dft_cents_error(samples: &[f32], expected_hz: f64, sr: f32) -> f64 {
    const COARSE_HALF_STEPS: i32 = 60;
    const COARSE_STEP_CENTS: f64 = 0.5;
    const FINE_HALF_STEPS: i32 = 25;
    const FINE_STEP_CENTS: f64 = 0.04;

    let (mut best_c, mut best_p) = (0.0_f64, -1.0_f64);
    for k in -COARSE_HALF_STEPS..=COARSE_HALF_STEPS {
        let c = f64::from(k) * COARSE_STEP_CENTS;
        let p = goertzel_hann_power(samples, expected_hz * (c / CENTS_PER_OCT).exp2(), sr);
        if p > best_p {
            (best_p, best_c) = (p, c);
        }
    }
    let center = best_c;
    for k in -FINE_HALF_STEPS..=FINE_HALF_STEPS {
        let c = center + f64::from(k) * FINE_STEP_CENTS;
        let p = goertzel_hann_power(samples, expected_hz * (c / CENTS_PER_OCT).exp2(), sr);
        if p > best_p {
            (best_p, best_c) = (p, c);
        }
    }
    best_c
}

#[must_use]
pub fn max_abs_step(samples: &[f32]) -> f32 {
    samples
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max)
}

#[must_use]
pub fn voice_cfg(voice: VoicePreset) -> VoiceSynthConfig {
    VoiceSynthConfig {
        voice,
        model: VoiceSynthModel::Formant,
        vibrato_depth: voice.vibrato_depth_cents() * 0.01,
        breathiness: voice.breathiness(),
        sample_rate: VOCAL_SR,
        base_midi: voice.default_base_midi(),
        ..VoiceSynthConfig::default()
    }
}

#[must_use]
pub fn none_inputs(count: usize) -> Vec<DataValue> {
    (0..count).map(|_| DataValue::None).collect()
}

#[must_use]
pub fn render_single_word(voice: VoicePreset, word: &str, midi: u8, dur_sec: f32) -> Vec<f32> {
    let notes = [SungSyllableNote {
        text: String::from(word),
        midi_note: midi,
        start_sec: 0.0,
        duration_sec: dur_sec,
        velocity: 0.88,
    }];
    synthesize_sung_phrase(&voice_cfg(voice), &notes, dur_sec + 0.05, VOCAL_SR).left
}

#[must_use]
pub fn build_c4_sine_sample(asset_sr: f32) -> Arc<Vec<f32>> {
    let len = (asset_sr * 2.2) as usize;
    let f0 = midi_hz(60);
    Arc::new(
        (0..len)
            .map(|i| {
                let ph = core::f64::consts::TAU * f0 * (i as f64) / f64::from(asset_sr);
                (0.75 * ph.sin() + 0.20 * (2.0 * ph).sin()) as f32
            })
            .collect(),
    )
}

pub fn render_waveguide_note(note: u8, vel: f32, sr: f32, dur_s: f32) -> Vec<f32> {
    let mut node = WaveguideNode::default();
    (node.feedback, node.damping, node.stiffness) = (0.9985, 0.42, 0.14);
    (node.body_size, node.tone, node.exciter) = (0.55, 0.92, 0.7);
    node.activate(f64::from(sr), BLOCK_FRAMES);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, MONO_CHANNELS, 0);
    let blocks = ((dur_s * sr) as usize / BLOCK_FRAMES).max(8);
    let mut out = Vec::with_capacity(blocks * BLOCK_FRAMES);
    for b in 0..blocks {
        let midi = if b == 0 {
            DataValue::Midi(PooledBuffer::new(vec![note_on_ev(0, 0, note, vel)]))
        } else {
            DataValue::None
        };
        let inputs = vec![
            DataValue::Audio(pool.get_audio_buffer_zeroed(BLOCK_FRAMES, MONO_CHANNELS)),
            midi,
            DataValue::Control(440.0),
            DataValue::Control(0.42),
            DataValue::Control(0.9985),
            DataValue::Control(0.14),
            DataValue::Control(0.20),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.7),
            DataValue::Control(0.55),
            DataValue::Control(0.92),
        ];
        let res = node.process_buffer(DataBatch::new(inputs), BLOCK_FRAMES, &mut pool, &ctx);
        out.extend_from_slice(res[0].as_audio().expect("audio").as_raw());
        res.return_to_pool(&mut pool);
    }
    out
}

pub fn render_modal_note(mat: Material, note: u8, vel: f32, sr: f32, dur_s: f32) -> Vec<f32> {
    let mut node = ModalSynthNode::default();
    (node.material, node.damping, node.brightness) = (mat as u8 as f32, 0.72, 0.75);
    node.activate(f64::from(sr), BLOCK_FRAMES);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, MONO_CHANNELS, 0);
    let blocks = ((dur_s * sr) as usize / BLOCK_FRAMES).max(8);
    let mut out = Vec::with_capacity(blocks * BLOCK_FRAMES);
    for b in 0..blocks {
        let midi = if b == 0 {
            DataValue::Midi(PooledBuffer::new(vec![note_on_ev(0, 0, note, vel)]))
        } else {
            DataValue::None
        };
        let inputs = vec![
            DataValue::Audio(pool.get_audio_buffer_zeroed(BLOCK_FRAMES, MONO_CHANNELS)),
            midi,
            DataValue::Control(440.0),
            DataValue::Control(0.72),
            DataValue::Control(0.75),
            DataValue::Control(mat as u8 as f32),
            DataValue::Control(1.0),
        ];
        let res = node.process_buffer(DataBatch::new(inputs), BLOCK_FRAMES, &mut pool, &ctx);
        out.extend_from_slice(res[0].as_audio().expect("audio").as_raw());
        res.return_to_pool(&mut pool);
    }
    out
}

pub fn render_additive_note(note: u8, vel: f32, sr: f32, dur_s: f32) -> Vec<f32> {
    let mut node = AdditiveNode::default();
    (node.partials_count, node.tilt, node.percussion) = (8.0, 0.85, 0.45);
    (node.attack, node.decay, node.sustain, node.release) = (0.004, 0.16, 0.88, 0.08);
    node.activate(f64::from(sr), BLOCK_FRAMES);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, MONO_CHANNELS, 0);
    let blocks = ((dur_s * sr) as usize / BLOCK_FRAMES).max(8);
    let mut out = Vec::with_capacity(blocks * BLOCK_FRAMES);
    for b in 0..blocks {
        let midi = if b == 0 {
            DataValue::Midi(PooledBuffer::new(vec![note_on_ev(0, 0, note, vel)]))
        } else {
            DataValue::None
        };
        let res = node.process_buffer(DataBatch::new(vec![midi]), BLOCK_FRAMES, &mut pool, &ctx);
        out.extend_from_slice(res[0].as_audio().expect("audio").as_raw());
        res.return_to_pool(&mut pool);
    }
    out
}

pub fn render_wavetable_note(note: u8, vel: f32, sr: f32, dur_s: f32) -> Vec<f32> {
    let mut node = WavetableNode {
        midi_controlled: 1.0,
        morph: 0.42,
        attack: 0.005,
        decay: 0.15,
        sustain: 0.85,
        release: 0.12,
        ..WavetableNode::default()
    };
    node.activate(f64::from(sr), BLOCK_FRAMES);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, MONO_CHANNELS, 0);
    let blocks = ((dur_s * sr) as usize / BLOCK_FRAMES).max(8);
    let mut out = Vec::with_capacity(blocks * BLOCK_FRAMES);
    for b in 0..blocks {
        if b == 0 {
            node.handle_midi_event(note_on_ev(0, 0, note, vel));
        }
        let mut inputs = none_inputs(11);
        inputs[1] = DataValue::Control(0.42);
        inputs[10] = DataValue::Control(1.0);
        let res = node.process_buffer(DataBatch::new(inputs), BLOCK_FRAMES, &mut pool, &ctx);
        out.extend_from_slice(res[0].as_audio().expect("audio").as_raw());
        res.return_to_pool(&mut pool);
    }
    out
}

pub fn render_granular_note(note: u8, vel: f32, sr: f32, dur_s: f32, coherent: bool) -> Vec<f32> {
    let (size_ms, density, spray) = if coherent {
        (460.0, 2.0, 0.0)
    } else {
        (160.0, 32.0, 0.05)
    };
    let mut node = GranularNode::default();
    (node.size, node.density, node.spray, node.pan_spray) = (size_ms, density, spray, 0.0);
    node.handle_message(GraphMessage::LoadSample {
        note: 60,
        data: build_c4_sine_sample(48_000.0),
        sample_rate: Some(48_000.0),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    node.activate(f64::from(sr), BLOCK_FRAMES);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, STEREO_CHANNELS, 0);
    if coherent {
        node.max_grains = 1;
    }
    let blocks = ((dur_s * sr) as usize / BLOCK_FRAMES).max(8);
    let mut out = Vec::with_capacity(blocks * BLOCK_FRAMES);
    for b in 0..blocks {
        if b == 0 {
            node.handle_midi_event(note_on_ev(0, 0, note, vel));
        }
        let inputs = vec![
            DataValue::Control(0.02),
            DataValue::Control(spray),
            DataValue::Control(size_ms),
            DataValue::Control(density),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
        ];
        let res = node.process_buffer(DataBatch::new(inputs), BLOCK_FRAMES, &mut pool, &ctx);
        out.extend(
            res[0]
                .as_audio()
                .expect("audio")
                .as_raw()
                .iter()
                .step_by(2)
                .copied(),
        );
        res.return_to_pool(&mut pool);
    }
    out
}
