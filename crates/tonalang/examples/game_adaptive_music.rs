//! Adaptive game soundtrack example using `tonalang::prelude::*`.
//!
//! Demonstrates a 4-stage interactive music state machine inside an interleaved callback loop:
//! 1. Exploration loop (`AudioRuntime::from_script` + `render_interleaved_into`)
//! 2. Live danger-proximity filter sweep (`update_parameter_live`)
//! 3. Bar-quantized combat transition (`hot_reload_script`)
//! 4. Click-free warm seek into the victory cadence (`seek_to_beat_warm`)

use std::path::PathBuf;

use tonalang::prelude::*;

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const SAMPLE_RATE_U32: u32 = 48_000;
const STEREO_CHANNELS: u16 = 2;
const BLOCK_FRAMES: usize = 512;
const BLOCK_SAMPLES: usize = BLOCK_FRAMES * (STEREO_CHANNELS as usize);
const EXPLORE_BLOCKS: usize = 120;
const INTENSITY_RAMP_BLOCKS: usize = 120;
const BOSS_TRANSITION_BLOCKS: usize = 220;
const VICTORY_OUTRO_BLOCKS: usize = 100;

const VICTORY_TARGET_BEAT: f64 = 8.0;
const WARM_PREROLL_BEATS: f64 = 1.0;
const BASE_PAD_CUTOFF_HZ: f32 = 650.0;
const RAMP_EXTRA_CUTOFF_HZ: f32 = 2_400.0;
const DEFAULT_WAV_FILENAME: &str = "game_adaptive_music.wav";
const FLAC_EXTENSION: &str = "flac";

const EXPLORATION_CUE: &str = r#"bpm: 112
root: D2
scale: #dorian

pad  = PolySynth(voices: 6, waveform: #saw, cutoff: 700hz, res: 0.25, attack: 160ms, release: 700ms)
    .reverb(0.32, decay: 0.72)
arp  = PolySynth(voices: 4, waveform: #triangle, cutoff: 1.6khz, decay: 220ms, sustain: 0.15)
    .delay(time: 3/16, feedback: 0.35, mix: 0.22)
bass = PolySynth(voices: 1, waveform: #sine, cutoff: 150hz)

#explore 4bars {
    pad  [Dm9:2bars G13:2bars]
    bass [D1:2bars G1:2bars]
    arp  [D4 F4 A4 C5  E5 C5 A4 F4  G3 B3 D4 F4  A4 F4 D4 B3]
}

song {
    #explore
}
"#;

const BOSS_ENCOUNTER_CUE: &str = r#"bpm: 136
root: D2
scale: #phrygian

pad   = PolySynth(voices: 6, waveform: #saw, cutoff: 2.2khz, res: 0.38, attack: 35ms, release: 280ms)
    .reverb(0.24, decay: 0.55)
lead  = PolySynth(voices: 4, waveform: #saw, cutoff: 2.8khz, res: 0.42, detune: 0.20)
    .chorus(rate: 0.9hz, depth: 0.50, mix: 0.40)
bass  = PolySynth(voices: 1, waveform: #saw, cutoff: 340hz, res: 0.35, drive: 0.25)
kick  = Drum(#kick, punch: 0.90)
snare = Drum(#snare, snap: 0.50)
hat   = Drum(#hat_closed)

#combat 2bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [x x x x  x x x x  x x x x  x x x*2 x]
    bass  [D1 D1 Eb1 D1  F1 Eb1 D1 C1]
    pad   [Dm:1bar Ebmaj7:1bar]
    lead  [D4 Eb4 F4 A4  Bb4 A4 F4 D4]
}

#victory 2bars {
    kick  [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    pad   [Dmaj9:2bars]
    bass  [D1:2bars]
    lead  [D4 F#4 A4 C#5  D5 A4 F#4 D4]
}

song {
    #combat
    #victory
}
"#;

fn resolve_output_path() -> PathBuf {
    std::env::args().nth(1).map_or_else(
        || std::env::temp_dir().join(DEFAULT_WAV_FILENAME),
        PathBuf::from,
    )
}

fn render_blocks(
    runtime: &mut AudioRuntime,
    captured: &mut Vec<f32>,
    block_count: usize,
    mut per_block: impl FnMut(&mut AudioRuntime, usize),
) -> f32 {
    let mut callback_buf = [0.0_f32; BLOCK_SAMPLES];
    let mut max_peak = 0.0_f32;

    for idx in 0..block_count {
        per_block(runtime, idx);
        let frames = runtime.render_interleaved_into(&mut callback_buf);
        assert_eq!(frames, BLOCK_FRAMES);
        for &sample in &callback_buf {
            assert!(sample.is_finite(), "non-finite sample rendered");
            max_peak = max_peak.max(sample.abs());
        }
        captured.extend_from_slice(&callback_buf);
    }
    max_peak
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out_path = resolve_output_path();
    let total_blocks =
        EXPLORE_BLOCKS + INTENSITY_RAMP_BLOCKS + BOSS_TRANSITION_BLOCKS + VICTORY_OUTRO_BLOCKS;
    let mut captured_pcm = Vec::with_capacity(total_blocks * BLOCK_SAMPLES);

    let mut runtime = AudioRuntime::from_script(EXPLORATION_CUE, SAMPLE_RATE_HZ)?;

    // Stage 1: Calm exploration loop
    let peak_explore = render_blocks(&mut runtime, &mut captured_pcm, EXPLORE_BLOCKS, |_, _| {});

    // Stage 2: Enemy proximity rises -> continuous filter cutoff ramp on exploration pad
    let peak_ramp = render_blocks(
        &mut runtime,
        &mut captured_pcm,
        INTENSITY_RAMP_BLOCKS,
        |rt, step| {
            let intensity = (step as f32) / (INTENSITY_RAMP_BLOCKS as f32);
            let cutoff_hz = intensity.mul_add(RAMP_EXTRA_CUTOFF_HZ, BASE_PAD_CUTOFF_HZ);
            rt.update_parameter_live("pad", "cutoff", cutoff_hz);
        },
    );

    // Stage 3: Boss encounter triggered -> bar-quantized hot-reload to combat cue
    let warnings = runtime.hot_reload_script(BOSS_ENCOUNTER_CUE)?;
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    let peak_boss = render_blocks(
        &mut runtime,
        &mut captured_pcm,
        BOSS_TRANSITION_BLOCKS,
        |_, _| {},
    );

    // Stage 4: Boss defeated -> click-free warm seek to beat 8.0 (#victory section)
    runtime.seek_to_beat_warm(VICTORY_TARGET_BEAT, WARM_PREROLL_BEATS);
    let peak_victory = render_blocks(
        &mut runtime,
        &mut captured_pcm,
        VICTORY_OUTRO_BLOCKS,
        |_, _| {},
    );

    let total_frames = captured_pcm.len() / usize::from(STEREO_CHANNELS);
    let rendered = RenderedAudio {
        samples: captured_pcm,
        sample_rate: SAMPLE_RATE_U32,
        channels: STEREO_CHANNELS,
        bpm: runtime.bpm,
        duration_secs: (total_frames as f64) / f64::from(SAMPLE_RATE_U32),
        warnings: Vec::new(),
    };
    let is_flac = out_path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(FLAC_EXTENSION));
    let bytes = if is_flac {
        rendered.to_flac16_bytes()?
    } else {
        rendered.to_wav16_bytes()?
    };
    std::fs::write(&out_path, bytes)?;

    assert!(
        peak_explore > 0.01 && peak_ramp > 0.01 && peak_boss > 0.02 && peak_victory > 0.01,
        "all 4 game stages must render audible audio: explore={peak_explore}, ramp={peak_ramp}, boss={peak_boss}, victory={peak_victory}"
    );
    println!(
        "Rendered {total_frames} adaptive game frames to {} (peaks: explore={peak_explore:.3}, ramp={peak_ramp:.3}, boss={peak_boss:.3}, victory={peak_victory:.3})",
        out_path.display()
    );
    Ok(())
}
