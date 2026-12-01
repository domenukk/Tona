//! End-to-end integration test verifying that Tonalang `Sample("path.sfz")` loads multi-zone
//! `.sfz` instruments with velocity layers and round-robin variations via `SfzLoader` and
//! `GraphMessage::LoadSampleZonesWithArticulations`.

use std::f32::consts::TAU;

use audio_engine::io::{BitDepth, DitherType, WavWriter};
use tonalang::{compile_file, runtime::AudioRuntime};

const SAMPLE_RATE_HZ: u32 = 48_000;
const SAMPLE_RATE_F32: f32 = 48_000.0;
const TONE_FRAMES: usize = 12_000;
const RENDER_FRAMES_TWO_BEATS: usize = 48_000;
const BLOCK_FRAMES: usize = 256;
const AMP_LINEAR: f32 = 0.65;
const FREQ_RR1_HZ: f32 = 220.0;
const FREQ_RR2_HZ: f32 = 880.0;
const FREQ_LOUD_HZ: f32 = 440.0;
const MIN_AUDIBLE_RMS: f32 = 0.02;
const MIN_SPECTRAL_RATIO: f32 = 2.0;

fn write_mono_sine_wav(path: &std::path::Path, freq_hz: f32) {
    let mut pcm = Vec::with_capacity(TONE_FRAMES);
    for i in 0..TONE_FRAMES {
        let t = (i as f32) / SAMPLE_RATE_F32;
        pcm.push((TAU * freq_hz * t).sin() * AMP_LINEAR);
    }
    let file = std::fs::File::create(path).expect("create wav file");
    let mut writer = WavWriter::new(file, SAMPLE_RATE_HZ, 1, DitherType::None, BitDepth::Pcm16)
        .expect("create wav writer");
    writer.write_samples(&pcm).expect("write wav samples");
    writer.finalize().expect("finalize wav");
}

fn goertzel_power(samples: &[f32], target_hz: f32) -> f32 {
    let omega = TAU * target_hz / SAMPLE_RATE_F32;
    let coeff = 2.0 * omega.cos();
    let mut s_prev = 0.0_f32;
    let mut s_prev2 = 0.0_f32;
    for &x in samples {
        let s = x + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2
}

fn render_mono(script_path: &std::path::Path, frames: usize) -> Vec<f32> {
    let compiled = compile_file(script_path);
    assert!(
        compiled.diagnostics.is_empty(),
        "expected 0 diagnostics, got: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let mut rt = AudioRuntime::new(SAMPLE_RATE_F32);
    rt.load_graph(graph, false);
    rt.play();
    let mut out = Vec::with_capacity(frames);
    while out.len() < frames {
        let n = BLOCK_FRAMES.min(frames - out.len());
        let (left, right) = rt.process_block(n);
        for (&l, &r) in left.iter().zip(right.iter()) {
            out.push(f32::midpoint(l, r));
        }
    }
    out
}

#[test]
fn sample_sfz_loads_velocity_layers_and_cycles_round_robin_zones() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let audio_dir = root.join("audio");
    std::fs::create_dir_all(&audio_dir).expect("create audio dir");

    write_mono_sine_wav(&audio_dir.join("soft_rr1.wav"), FREQ_RR1_HZ);
    write_mono_sine_wav(&audio_dir.join("soft_rr2.wav"), FREQ_RR2_HZ);
    write_mono_sine_wav(&audio_dir.join("loud.wav"), FREQ_LOUD_HZ);

    let sfz_body = "\
<region> sample=soft_rr1.wav lokey=0 hikey=127 pitch_keycenter=60 lovel=1 hivel=80 seq_length=2 seq_position=1 ampeg_attack=0.001 ampeg_release=0.02
<region> sample=soft_rr2.wav lokey=0 hikey=127 pitch_keycenter=60 lovel=1 hivel=80 seq_length=2 seq_position=2 ampeg_attack=0.001 ampeg_release=0.02
<region> sample=loud.wav lokey=0 hikey=127 pitch_keycenter=60 lovel=81 hivel=127 ampeg_attack=0.001 ampeg_release=0.02
";
    let kit_path = audio_dir.join("kit.sfz");
    std::fs::write(&kit_path, sfz_body).expect("write kit.sfz");
    let kit_path_str = kit_path
        .to_str()
        .expect("utf-8 kit.sfz path")
        .replace('\\', "/");

    let script_path = root.join("song.tona");
    // Beat 0: soft RR1 (220 Hz); Beat 1: soft RR2 (880 Hz); Beat 2: loud velocity layer (440 Hz)
    let script = format!(
        "\
bpm: 120
mastering: #raw
automix: off
inst = Sample(\"{kit_path_str}\", rr_mode: #cycle)
#a 1bar {{
    inst [C4@0.4:2 _:2 C4@0.4:2 _:2 C4@0.95:2 _:6]
}}
song {{ #a }}
"
    );
    std::fs::write(&script_path, script).expect("write song.tona");

    let mono = render_mono(&script_path, RENDER_FRAMES_TWO_BEATS * 2);
    let beat_frames = SAMPLE_RATE_HZ as usize / 2; // 120 BPM = 0.5 s/beat
    let win0 = &mono[1_000..8_000];
    let win1 = &mono[beat_frames + 1_000..beat_frames + 8_000];
    let win2 = &mono[2 * beat_frames + 1_000..2 * beat_frames + 8_000];

    for (idx, w) in [win0, win1, win2].iter().enumerate() {
        let rms = (w.iter().map(|s| s * s).sum::<f32>() / (w.len() as f32)).sqrt();
        assert!(
            rms >= MIN_AUDIBLE_RMS,
            "hit {idx} must be audible (rms={rms:.4})"
        );
    }

    let p0_220 = goertzel_power(win0, FREQ_RR1_HZ);
    let p0_880 = goertzel_power(win0, FREQ_RR2_HZ);
    let p1_220 = goertzel_power(win1, FREQ_RR1_HZ);
    let p1_880 = goertzel_power(win1, FREQ_RR2_HZ);
    let p2_440 = goertzel_power(win2, FREQ_LOUD_HZ);
    let p2_220 = goertzel_power(win2, FREQ_RR1_HZ);

    assert!(
        p0_220 > p0_880 * MIN_SPECTRAL_RATIO,
        "beat 0 should trigger RR1 (220 Hz): p220={p0_220}, p880={p0_880}"
    );
    assert!(
        p1_880 > p1_220 * MIN_SPECTRAL_RATIO,
        "beat 1 should cycle to RR2 (880 Hz): p880={p1_880}, p220={p1_220}"
    );
    assert!(
        p2_440 > p2_220 * MIN_SPECTRAL_RATIO,
        "beat 2 (vel=0.95) should select loud layer (440 Hz): p440={p2_440}, p220={p2_220}"
    );
}
