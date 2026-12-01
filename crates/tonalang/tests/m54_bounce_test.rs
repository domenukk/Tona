use tonalang::{
    compile,
    evaluator::{BounceInPlaceParams, bounce_clip_in_place},
};

/// True when some line of `script` consists of exactly `tokens` (canonical `song { }` / `mix { }`
/// rows align their columns, SPEC §13.4, so the spacing between tokens is not fixed).
fn has_row(script: &str, tokens: &[&str]) -> bool {
    script
        .lines()
        .any(|line| line.split_whitespace().eq(tokens.iter().copied()))
}

#[test]
fn test_bounce_in_place_4_bar_lead_rms_parity_and_ast_update() {
    let script = r#"
bpm: 120

lead = Saw().lpf(cutoff: 1.8khz)

#verse 4bars {
    lead [C4 _ Eb4 _  G4 _ Bb4 _  C5 _ Bb4 _  G4 _ Eb4 _]
}

song {
    lead 1 #verse
}
"#;

    let params = BounceInPlaceParams {
        track_id: "lead".to_string(),
        start_beat: 0.0,
        duration_beats: 16.0,
        tail_seconds: 0.0,
        sample_rate: 44100,
        bpm: 120.0,
        meter_bpb: 4.0,
        target_audio_track: None,
    };

    let result =
        bounce_clip_in_place(script, &params).expect("Bounce in place failed for 4-bar lead");

    // 1. RMS parity check: synth output and rendered WAV must match within +-0.1 dB
    assert!(
        result.rms_difference_db <= 0.1,
        "RMS difference between synth ({:.2} dB) and WAV ({:.2} dB) was {:.3} dB (expected <= 0.1 dB)",
        result.synth_rms_db,
        result.rendered_rms_db,
        result.rms_difference_db,
    );

    // 2. Bar index and duration
    assert_eq!(result.punch_in_bar, 1);
    assert_eq!(result.duration_bars, 4);

    // 3. CAS and alias paths
    assert!(result.cas_path.starts_with(".tona/samples/sha256/"));
    assert!(
        std::path::Path::new(&result.cas_path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
    );
    assert_eq!(result.clip_rel_path, "audio/bounce/lead_bar1.wav");
    assert_eq!(result.sha256_hex.len(), 64);
    assert!(!result.wav_bytes.is_empty(), "expected non-empty");

    // 4. Source code transformations. `#beats` is the default `warp:` (SPEC §14.2) and canonical
    // form omits defaults, so the bounced audio track is declared as plain `Audio()`.
    let updated = &result.updated_script;
    assert!(
        updated.contains("lead_audio = Audio()"),
        "Expected audio track declaration in updated script:\n{updated}"
    );
    assert!(
        has_row(
            updated,
            &[
                "lead_audio",
                "1",
                "\"audio/bounce/lead_bar1.wav\"",
                "dur:",
                "4bars",
                "bpm:",
                "120"
            ]
        ),
        "Expected song audio clip row in updated script:\n{updated}"
    );
    assert!(
        has_row(updated, &["lead", "mute"]),
        "Expected original synth track to be muted in updated script:\n{updated}"
    );

    // 5. Updated script must compile cleanly without syntax errors
    let res = compile(&result.updated_script);
    assert!(
        res.graph.is_some(),
        "Updated script had compilation errors: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_bounce_in_place_bar_5_punch_in() {
    let script = r#"
bpm: 120

bass = Pulse().lpf(cutoff: 800hz)

#verse 4bars {
    bass [C2 _ C2 _  Eb2 _ G2 _]
}

song {
    bass 1 #verse
    bass 5 #verse
}
"#;

    let params = BounceInPlaceParams {
        track_id: "bass".to_string(),
        start_beat: 16.0, // Bar 5 in 4/4
        duration_beats: 16.0,
        tail_seconds: 0.0,
        sample_rate: 44100,
        bpm: 120.0,
        meter_bpb: 4.0,
        target_audio_track: Some("bass_bounce".to_string()),
    };

    let result = bounce_clip_in_place(script, &params).expect("Bounce in place failed at bar 5");

    assert_eq!(result.punch_in_bar, 5);
    assert_eq!(result.clip_rel_path, "audio/bounce/bass_bar5.wav");
    assert_eq!(result.audio_track_name, "bass_bounce");
    assert!(
        result
            .updated_script
            .contains("bass_bounce  5  \"audio/bounce/bass_bar5.wav\"")
    );
    assert!(result.rms_difference_db <= 0.1);
}
