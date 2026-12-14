use std::sync::Mutex;

use tonband::{
    buffer_pool::{AudioBufferPool, PooledBuffer, set_allow_pool_expansion},
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBuffer, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::pitch_lock::{PITCH_LOCK_MODE_MELODY, PitchLockNode},
};

pub static ENV_LOCK: Mutex<()> = Mutex::new(());

pub const SAMPLE_RATE_44K: f32 = 44_100.0;
pub const BLOCK_FRAMES: usize = 512;
pub const CENTS_PER_OCTAVE: f32 = 1_200.0;

const ENV_REQUIRE_SVS_WEIGHTS: &str = "TONBAND_REQUIRE_SVS_WEIGHTS";

pub struct MonoNodeHarness {
    pub pool: AudioBufferPool,
    pub transport: Transport,
    pub sample_rate: f64,
    pub delta_time: f32,
}

impl MonoNodeHarness {
    pub fn new(sample_rate: f32) -> Self {
        set_allow_pool_expansion(true);
        let transport = Transport {
            bpm: 120.0,
            ..Transport::default()
        };
        Self {
            pool: AudioBufferPool::new(),
            transport,
            sample_rate: f64::from(sample_rate),
            delta_time: 1.0 / sample_rate,
        }
    }

    pub fn create_mono_audio(data: &[f32]) -> DataValue {
        DataValue::Audio(AudioBuffer::from_pooled(
            PooledBuffer::new(data.to_vec()),
            1,
        ))
    }

    pub fn extract_audio(value: &DataValue) -> Vec<f32> {
        match value {
            DataValue::Audio(buf) => {
                let raw = buf.as_raw();
                let gain = buf.gain;
                if (gain - 1.0).abs() < f32::EPSILON {
                    raw.to_vec()
                } else {
                    raw.iter().map(|&x| x * gain).collect()
                }
            }
            _ => Vec::new(),
        }
    }
}

pub struct ScopedEnv {
    saved: Vec<(&'static str, Option<String>)>,
}

impl ScopedEnv {
    pub fn set(vars: &[(&'static str, Option<&str>)]) -> Self {
        let mut saved = Vec::with_capacity(vars.len());
        for &(k, v) in vars {
            let prev = match std::env::var(k) {
                Ok(val) => Some(val),
                Err(std::env::VarError::NotPresent) => None,
                Err(err) => panic!("invalid UTF-8 in {k}: {err}"),
            };
            saved.push((k, prev));
            // SAFETY: serialized via `ENV_LOCK`.
            unsafe {
                match v {
                    Some(s) => std::env::set_var(k, s),
                    None => std::env::remove_var(k),
                }
            }
        }
        Self { saved }
    }
}

impl Drop for ScopedEnv {
    fn drop(&mut self) {
        for (k, prev) in self.saved.drain(..) {
            // SAFETY: serialized via `ENV_LOCK`.
            unsafe {
                match prev {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
    }
}

fn formant_transfer_mag(freq_hz: f32) -> f32 {
    const FORMANTS: [(f32, f32); 3] = [(720.0, 90.0), (1_220.0, 120.0), (2_580.0, 170.0)];
    FORMANTS
        .iter()
        .map(|&(fc, bw)| {
            let r = freq_hz / fc;
            let d = freq_hz * bw / (fc * fc);
            let a = 1.0 - r * r;
            1.0 / a.hypot(d)
        })
        .product()
}

pub fn synth_formant_glottal_vowel(sr: f32, f0_hz: f32, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0_f32; frames];
    for h in 1..=28_u32 {
        let freq = (h as f32) * f0_hz;
        if freq >= 0.44 * sr {
            break;
        }
        let amp = formant_transfer_mag(freq) / (h as f32).powf(1.05);
        for (i, slot) in out.iter_mut().enumerate() {
            let t = (i as f32) / sr;
            *slot += amp * (std::f32::consts::TAU * freq * t).sin();
        }
    }
    let pk = out.iter().fold(1.0e-9_f32, |m, &s| m.max(s.abs()));
    for slot in &mut out {
        *slot = (*slot / pk) * 0.65;
    }
    out
}

pub fn goertzel_power(window: &[f32], freq_hz: f32, sr: f32) -> f32 {
    let n = window.len().max(1) as f32;
    let mut re = 0.0_f32;
    let mut im = 0.0_f32;
    for (i, &x) in window.iter().enumerate() {
        let hann = 0.5 * (1.0 - (std::f32::consts::TAU * (i as f32) / n).cos());
        let ph = std::f32::consts::TAU * freq_hz * (i as f32) / sr;
        re += x * hann * ph.cos();
        im -= x * hann * ph.sin();
    }
    let norm = 2.0 / n;
    (re * re + im * im) * norm * norm
}

pub fn spectral_centroid_in_band(window: &[f32], sr: f32, f_lo: f32, f_hi: f32) -> f32 {
    let mut weighted_sum = 0.0_f64;
    let mut power_sum = 0.0_f64;
    let step_hz = 25.0_f32;
    let steps = (((f_hi - f_lo).max(0.0) / step_hz).floor() as usize) + 1;
    for k in 0..steps {
        let f = (k as f32).mul_add(step_hz, f_lo);
        let p = f64::from(goertzel_power(window, f, sr));
        weighted_sum += f64::from(f) * p;
        power_sum += p;
    }
    if power_sum > 1.0e-18 {
        (weighted_sum / power_sum) as f32
    } else {
        f32::midpoint(f_lo, f_hi)
    }
}

pub fn process_mono_block(
    node: &mut PitchLockNode,
    harness: &mut MonoNodeHarness,
    block: &[f32],
    realtime_safety_checks: bool,
) -> Vec<f32> {
    let batch = DataBatch::new(vec![MonoNodeHarness::create_mono_audio(block)]);
    let ctx = ProcessContext {
        active_take: None,
        budget_start_time: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: harness.sample_rate,
        transport: &harness.transport,
        delta_time: harness.delta_time,
        channels: 1,
        node_id: tonband::graph::NodeId::default(),
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        budget_micros: u64::MAX,
        hardware_input: None,
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };
    let res =
        GraphNode::process_buffer(node, batch, BLOCK_FRAMES, &mut harness.pool, &ctx).into_inner();
    MonoNodeHarness::extract_audio(&res[0])
}

pub fn run_pitch_lock_mono(
    input: &[f32],
    sr: f32,
    ref_pitch_hz: f32,
    midi_target: u8,
    preserve_formants: bool,
) -> Vec<f32> {
    run_pitch_lock_mono_with_mix(input, sr, ref_pitch_hz, midi_target, preserve_formants, 1.0)
}

pub fn run_pitch_lock_mono_with_mix(
    input: &[f32],
    sr: f32,
    ref_pitch_hz: f32,
    midi_target: u8,
    preserve_formants: bool,
    mix: f32,
) -> Vec<f32> {
    let mut harness = MonoNodeHarness::new(sr);
    let mut node = PitchLockNode::default();
    node.activate(f64::from(sr), BLOCK_FRAMES);
    node.set_parameter(
        "mode",
        DataValue::Control(f32::from(PITCH_LOCK_MODE_MELODY)),
    );
    node.set_parameter("reference_pitch", DataValue::Control(ref_pitch_hz));
    node.set_parameter("speed", DataValue::Control(1.0));
    node.set_parameter("amount", DataValue::Control(1.0));
    node.set_parameter("mix", DataValue::Control(mix));
    node.set_parameter(
        "formant_preserve",
        DataValue::Control(if preserve_formants { 1.0 } else { 0.0 }),
    );
    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: midi_target,
            velocity: 0.92,
        },
    });

    let mut out = Vec::with_capacity(input.len());
    for chunk in input.chunks(BLOCK_FRAMES) {
        let mut block = vec![0.0_f32; BLOCK_FRAMES];
        block[..chunk.len()].copy_from_slice(chunk);
        let data = process_mono_block(&mut node, &mut harness, &block, false);
        out.extend_from_slice(&data[..chunk.len()]);
    }
    out
}

pub fn check_svs_weights_or_require_env() -> bool {
    let available = tonband::dsp::vocal_synth::is_techsinger_svs_available();
    assert!(
        available || std::env::var_os(ENV_REQUIRE_SVS_WEIGHTS).is_none(),
        "TONBAND_REQUIRE_SVS_WEIGHTS is set, but TechSinger SVS weights were not found"
    );
    available
}
