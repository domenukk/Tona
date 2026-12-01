//! Regression suite verifying offline/native `// @mix` polarity, stereo width, and pre-fader
//! sends, lossless-only audio clip consolidation, and full-arrangement track freeze duration.

use tonalang::{
    ffi_offline_render::{
        OfflineAudioRenderPayload, OfflineRenderDefaults, OfflineRenderRequest,
        render_offline_audio_window,
    },
    lens::{
        arrangement_and_fx::chain_mutations::freeze_track_in_source,
        extract_document_lens,
        mix::{
            TrackMixMutation, set_track_phase_invert_in_source, set_track_send_pre_fader_in_source,
            set_track_stereo_width_in_source, update_mix_row,
        },
        workspace::consolidate_track_clips_in_source,
    },
    runtime::SampleBuffer,
};

fn render_master(src: &str) -> OfflineAudioRenderPayload {
    let lens = extract_document_lens(src);
    let empty_samples: [(&String, &SampleBuffer); 0] = [];
    render_offline_audio_window(
        src,
        &lens,
        empty_samples,
        OfflineRenderDefaults {
            sample_rate: 48_000.0,
            bpm: lens.bpm,
        },
        OfflineRenderRequest {
            duration_seconds: Some(2.0),
            track_id: None,
            bit_depth: Some(32),
            sample_rate: Some(48_000),
            start_beat: Some(0.0),
            end_beat: Some(4.0),
            section_name: None,
        },
    )
}

#[test]
fn offline_render_honors_invert_phase_stereo_width_and_prefader_sends() {
    // 1. Phase-cancellation null test: two identical Saw tracks where `b` has `invert_phase=true`
    // must null cleanly relative to the in-phase sum.
    let in_phase_src = "\
bpm: 120
a = Sine()
b = Sine()
#part 1bar {
    a [A4 A4 A4 A4]
    b [A4 A4 A4 A4]
}
mix {
    a: -6db
    b: -6db
}
";
    let inverted_src =
        set_track_phase_invert_in_source(in_phase_src, "b", true).expect("set phase invert");
    let in_phase = render_master(in_phase_src);
    let cancelled = render_master(&inverted_src);
    let in_phase_peak = in_phase
        .left
        .iter()
        .chain(&in_phase.right)
        .fold(0.0_f32, |acc, s| acc.max(s.abs()));
    let cancelled_peak = cancelled
        .left
        .iter()
        .chain(&cancelled.right)
        .fold(0.0_f32, |acc, s| acc.max(s.abs()));
    assert!(
        in_phase_peak > 0.05,
        "in-phase pair must produce audible signal, got peak {in_phase_peak}"
    );
    assert!(
        cancelled_peak < 1.0e-4,
        "invert_phase=true must phase-cancel identical Sine track in offline render, got peak {cancelled_peak}"
    );

    // 2. Stereo width = 0.0 collapses panned/wide stereo track to mono (`|L - R| < 1e-4`).
    let wide_src = "\
bpm: 120
pad = Saw(unison: 4, detune: 25, spread: 1.0)
#part 1bar {
    pad [C4 E4 G4 B4]
}
mix {
    pad: -6db
}
";
    let mono_src = set_track_stereo_width_in_source(wide_src, "pad", 0.0).expect("set width 0.0");
    let mono = render_master(&mono_src);
    let max_side = mono
        .left
        .iter()
        .zip(&mono.right)
        .fold(0.0_f32, |acc, (l, r)| acc.max((l - r).abs()));
    let mono_energy: f64 = mono.left.iter().map(|s| f64::from(*s).powi(2)).sum();
    assert!(mono_energy > 0.1, "width=0.0 render must remain audible");
    assert!(
        max_side < 1.0e-4,
        "width=0.0 must collapse stereo side signal to mono, got max |L-R|={max_side}"
    );

    // 3. Pre-fader send remains clearly audible even when channel fader is pulled to -60 dB.
    let base_send_src = "\
bpm: 120
send_1 = Amplifier(gain: 1.0)
lead = Sine()
#part 1bar {
    lead [A4 A4 A4 A4]
}
mix {
    lead: 0db
    send_1: 0db
}
";
    let post_fader_src = update_mix_row(
        base_send_src,
        "lead",
        &TrackMixMutation {
            volume_db: Some(-60.0),
            sends: vec![(String::from("send_1"), 0.0)],
            ..TrackMixMutation::default()
        },
    )
    .expect("set post-fader send");
    let pre_fader_src = set_track_send_pre_fader_in_source(&post_fader_src, "lead", "send_1", true)
        .expect("set pre_fader");
    let post_render = render_master(&post_fader_src);
    let pre_render = render_master(&pre_fader_src);
    let post_rms = (post_render
        .left
        .iter()
        .map(|s| f64::from(*s).powi(2))
        .sum::<f64>()
        / (post_render.left.len().max(1) as f64))
        .sqrt();
    let pre_rms = (pre_render
        .left
        .iter()
        .map(|s| f64::from(*s).powi(2))
        .sum::<f64>()
        / (pre_render.left.len().max(1) as f64))
        .sqrt();
    assert!(
        pre_rms > post_rms * 25.0 && pre_rms > 0.02,
        "pre_fader:send_1=true must stay loud with -60dB track fader (pre_rms={pre_rms}, post_rms={post_rms})"
    );
}

#[test]
fn audio_clip_consolidate_protects_distinct_samples_and_heals_contiguous_splits() {
    let distinct_src = "\
bpm: 120
vox = Audio()

song {
    vox 1 \"samples/verse.wav\" dur: 2bars name: \"take_a\"
    vox 3 \"samples/chorus.wav\" dur: 2bars name: \"take_b\"
}
";
    let distinct_lens = extract_document_lens(distinct_src);
    let err =
        consolidate_track_clips_in_source(distinct_src, "vox", &[], None, None, &distinct_lens)
            .expect_err("consolidating distinct sample files must never silently discard clip 2");
    assert!(err.contains("distinct or non-contiguous audio clips"));

    let split_src = "\
bpm: 120
vox = Audio()

song {
    vox 1 \"samples/verse.wav\" from: 0beats dur: 2bars name: \"verse_L\"
    vox 3 \"samples/verse.wav\" from: 8beats dur: 2bars name: \"verse_R\"
}
";
    let split_lens = extract_document_lens(split_src);
    let healed = consolidate_track_clips_in_source(split_src, "vox", &[], None, None, &split_lens)
        .expect("contiguous split chunks of same sample must heal cleanly");
    assert!(
        healed.contains("\"samples/verse.wav\"") && healed.contains("dur: 4bars"),
        "healed split clip must span full 4 bars, got:\n{healed}"
    );
    assert_eq!(
        healed.matches("\"samples/verse.wav\"").count(),
        1,
        "healed split clip must collapse into a single row, got:\n{healed}"
    );
}

#[test]
fn freeze_track_spans_full_song_arrangement_end_bar() {
    let src = "\
bpm: 128
lead = Saw(cutoff: 1400hz)
#hook 4bars {
    lead [C4 E4 G4 B4]
}

song {
    lead 1 #hook dur: 4bars
    lead 17 #hook dur: 16bars
}
";
    let frozen = freeze_track_in_source(src, "lead", None)
        .expect("freeze_track_in_source succeeds")
        .new_source;
    assert!(
        frozen.contains("dur: 32bars"),
        "freezing a track whose song arrangement reaches end of bar 32 must span 32bars, got:\n{frozen}"
    );
}
