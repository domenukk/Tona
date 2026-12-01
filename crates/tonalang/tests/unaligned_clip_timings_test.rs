//! Verifies unaligned / off-grid / cross-section clip timings in `song { }` (parsing, evaluation,
//! audio event scheduling, clip derivation, and studio move/trim mutations) plus mud-free clip colors.

use tonalang::{
    compile,
    ffi_clip_derivation::extract_clips_from_source_for_track,
    ffi_studio_state::StudioArrangementClipState,
    lens::{
        extract_document_lens,
        workspace::{SongClipMutation, apply_song_clip_mutation_to_source},
    },
};

const BEATS_PER_BAR: f64 = 4.0;

fn clip_start_beat(clip: &StudioArrangementClipState) -> f64 {
    (clip.start_bar - 1.0) * BEATS_PER_BAR
}

fn clip_len_beats(clip: &StudioArrangementClipState) -> f64 {
    clip.length_bars * BEATS_PER_BAR
}

const STARTER_SONG: &str = r#"bpm: 128
root: C3
scale: #minor

sub = PolySynth(waveform: #sine, cutoff: 140hz, res: 0.15)
lead = PolySynth(waveform: #saw, cutoff: 1.45khz, res: 0.45)
kick = Drum(#kick, punch: 0.85)
snare = Drum(#snare, snap: 0.4)
hat = Drum(#hat_closed)
clap = Drum(#clap)

#intro 4bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    hat  [_ _ x _  _ _ x _  _ _ x _  _ _ x*2 _]
    clap [x(3, 8)]
    sub  [C2 _ C2 _  Eb2 _ G2 _]@0.9
    lead [C4 Eb4 G4 Bb4  G4 Eb4 C4 G3]@0.82
}

#drop 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ x*2 x*4]
    hat   [x o x o  x o x*2 _  x o x o  x o x*2 _]
    sub   [C2 C2 Eb2 C2  F2 F2 G2 Bb1]@0.95
    lead  [C5 Bb4 G4 Eb4  F4 G4 Eb4 C4]@0.92
}

song {
    #intro
    #drop
}
"#;

#[test]
fn unaligned_staggered_and_off_grid_clips_compile_schedule_and_derive_cleanly() {
    let source = r#"bpm: 128
root: C3
scale: #minor

sub = PolySynth(waveform: #sine)
lead = PolySynth(waveform: #saw)
kick = Drum(#kick)
snare = Drum(#snare)
clap = Drum(#clap)

#intro 4bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    sub  [C2 _ C2 _]
    lead [C4 Eb4 G4 Bb4]
    clap [x _ _ _]
}

#drop 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    lead  [C5 Bb4 G4 Eb4]
}

song {
    #intro
    #drop
    sub 1 _ dur: 8bars
    sub 1 #intro dur: 3.5bars name: "sub_early_cut"
    lead 1 _ dur: 8bars
    lead 1 + 1.5beats #intro dur: 2.75bars name: "lead_staggered"
    snare 1 _ dur: 8bars
    snare 4 + 3.5beats #drop dur: 2.25bars name: "snare_cross_seam"
    clap 1 _ dur: 8bars
    clap 2 + 0.37beats #intro dur: 5.13beats name: "clap_off_grid"
}
"#;

    let compiled = compile(source);
    let errors: Vec<_> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity.eq_ignore_ascii_case("error"))
        .collect();
    assert!(
        errors.is_empty(),
        "Unaligned song {{ }} must compile with zero errors, got: {errors:?}"
    );
    let graph = compiled.graph.expect("compiled audio graph");

    // Verify exact unaligned scheduled audio events on lead (1.5), snare (15.5), clap (4.37).
    let first_event_beat = |track: &str| -> f64 {
        graph
            .events
            .iter()
            .filter(|ev| ev.target_id.eq_ignore_ascii_case(track) && !ev.is_release())
            .map(|ev| ev.time_in_beats)
            .fold(f64::INFINITY, f64::min)
    };
    assert!(
        (first_event_beat("lead") - 1.5).abs() < 1e-3,
        "lead must start at unaligned beat 1.5, got {}",
        first_event_beat("lead")
    );
    assert!(
        (first_event_beat("snare") - 15.5).abs() < 1e-3,
        "snare pickup must start at beat 15.5 crossing bar 5.1 seam, got {}",
        first_event_beat("snare")
    );
    assert!(
        (first_event_beat("clap") - 4.37).abs() < 1e-3,
        "clap must start at off-grid beat 4.37, got {}",
        first_event_beat("clap")
    );

    // Verify derived arrangement clips preserve exact unaligned start_beat and length_beats.
    let lens = extract_document_lens(source);
    let sub_clips = extract_clips_from_source_for_track("sub", source, &lens, Some(&graph));
    let lead_clips = extract_clips_from_source_for_track("lead", source, &lens, Some(&graph));
    let kick_clips = extract_clips_from_source_for_track("kick", source, &lens, Some(&graph));
    let snare_clips = extract_clips_from_source_for_track("snare", source, &lens, Some(&graph));
    let clap_clips = extract_clips_from_source_for_track("clap", source, &lens, Some(&graph));

    assert!((clip_start_beat(&sub_clips[0]) - 0.0).abs() < 1e-3);
    assert!((clip_len_beats(&sub_clips[0]) - 14.0).abs() < 1e-3);

    assert!((clip_start_beat(&lead_clips[0]) - 1.5).abs() < 1e-3);
    assert!((clip_len_beats(&lead_clips[0]) - 11.0).abs() < 1e-3);

    assert!((clip_start_beat(&snare_clips[0]) - 15.5).abs() < 1e-3);
    assert!((clip_len_beats(&snare_clips[0]) - 9.0).abs() < 1e-3);

    assert!((clip_start_beat(&clap_clips[0]) - 4.37).abs() < 1e-3);
    assert!((clip_len_beats(&clap_clips[0]) - 5.13).abs() < 1e-3);

    // Verify no clip uses legacy muddy brown `#D49B54` and drum tracks have distinct colors.
    for clip in sub_clips
        .iter()
        .chain(&lead_clips)
        .chain(&kick_clips)
        .chain(&snare_clips)
        .chain(&clap_clips)
    {
        assert_ne!(
            clip.color_hex.to_ascii_uppercase(),
            "#D49B54",
            "Clip {} must never default to muddy brown #D49B54",
            clip.clip_id
        );
    }
    assert_ne!(kick_clips[0].color_hex, snare_clips[0].color_hex);
    assert_ne!(snare_clips[0].color_hex, clap_clips[0].color_hex);
}

#[test]
fn moving_and_trimming_clips_to_unaligned_cross_section_positions_resolves_cleanly() {
    let lens0 = extract_document_lens(STARTER_SONG);
    // 1. Move `lead_intro` from bar 1.1 to unaligned bar 1.625 (beat 2.5), overlapping `#drop` at beat 16.0.
    let (after_move, _) = apply_song_clip_mutation_to_source(
        STARTER_SONG,
        "lead",
        "lead_intro",
        &SongClipMutation::Move {
            new_start_bar: 1.625,
            target_track_id: None,
        },
        &lens0,
    )
    .expect("move lead_intro to unaligned beat 2.5");

    let compiled1 = compile(&after_move);
    let errs1: Vec<_> = compiled1
        .diagnostics
        .iter()
        .filter(|d| d.severity.eq_ignore_ascii_case("error"))
        .collect();
    assert!(
        errs1.is_empty(),
        "Moving lead_intro across #drop seam must produce 0 errors, got {errs1:?}\nSource:\n{after_move}"
    );
    let lens1 = extract_document_lens(&after_move);
    let lead_clips =
        extract_clips_from_source_for_track("lead", &after_move, &lens1, compiled1.graph.as_ref());
    assert_eq!(lead_clips.len(), 2);
    assert!(
        (clip_start_beat(&lead_clips[0]) - 2.5).abs() < 1e-3,
        "moved lead_intro should start at beat 2.5, got {}",
        clip_start_beat(&lead_clips[0])
    );
    assert!(
        (clip_len_beats(&lead_clips[0]) - 16.0).abs() < 1e-3,
        "moved lead_intro should keep 16.0 beats, got {}",
        clip_len_beats(&lead_clips[0])
    );
    assert!(
        (clip_start_beat(&lead_clips[1]) - 18.5).abs() < 1e-3,
        "overlapped lead_drop should trim start to 18.5, got {}",
        clip_start_beat(&lead_clips[1])
    );
    // Sibling tracks (`sub`) remain untouched at 0.0 and 16.0!
    let sub_clips =
        extract_clips_from_source_for_track("sub", &after_move, &lens1, compiled1.graph.as_ref());
    assert!((clip_start_beat(&sub_clips[0]) - 0.0).abs() < 1e-3);
    assert!((clip_start_beat(&sub_clips[1]) - 16.0).abs() < 1e-3);

    // 2. Trim `snare_drop` backward across the bar 5.1 seam to unaligned beat 15.37 and length 9.75 beats.
    let (after_trim, _) = apply_song_clip_mutation_to_source(
        &after_move,
        "snare",
        "snare_drop",
        &SongClipMutation::Trim {
            new_start_bar: 1.0 + 15.37 / 4.0,
            new_length_bars: 9.75 / 4.0,
        },
        &lens1,
    )
    .expect("trim snare_drop across seam to unaligned 15.37..25.12");

    let compiled2 = compile(&after_trim);
    let errs2: Vec<_> = compiled2
        .diagnostics
        .iter()
        .filter(|d| d.severity.eq_ignore_ascii_case("error"))
        .collect();
    assert!(
        errs2.is_empty(),
        "Off-grid cross-seam trim must produce 0 errors, got {errs2:?}\nSource:\n{after_trim}"
    );
    let lens2 = extract_document_lens(&after_trim);
    let snare_clips =
        extract_clips_from_source_for_track("snare", &after_trim, &lens2, compiled2.graph.as_ref());
    assert!(
        (clip_start_beat(&snare_clips[0]) - 15.37).abs() < 1e-3,
        "trimmed snare_drop should start at beat 15.37, got {}",
        clip_start_beat(&snare_clips[0])
    );
    assert!(
        (clip_len_beats(&snare_clips[0]) - 9.75).abs() < 1e-3,
        "trimmed snare_drop should have length 9.75 beats, got {}",
        clip_len_beats(&snare_clips[0])
    );
}
