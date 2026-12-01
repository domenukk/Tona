//! Integration tests for M20.1: Engine-Driven Active-Event `source_spans` Highlighting.

use tonalang::{compile, runtime::AudioRuntime};

fn slice_spans<'a>(
    source: &'a str,
    spans: &[tonalang::types::ActiveEventSourceSpan],
) -> Vec<&'a str> {
    spans
        .iter()
        .map(|s| &source[s.start_byte..s.end_byte])
        .collect()
}

#[test]
fn test_m20_1_step_lengths_ties_and_sub_groups_source_spans() {
    let source = "\
bpm: 128
acid = Saw(cutoff: 900hz)

#intro 1bars {
    acid [C2:4 D2 ~ [E2 G2]]
}
";
    let res = compile(source);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    // Beat 0.0..0.75 -> C2:4 (4 sixteenth steps = 1.0 beat) + instrument constructor 'acid'
    for &beat in &[0.0, 0.25, 0.5, 0.75] {
        let active = graph.active_source_spans_at_beat(beat);
        let texts = slice_spans(source, &active);
        assert!(
            texts.contains(&"C2:4"),
            "Expected 'C2:4' active at beat {beat}, got {texts:?}"
        );
        assert!(
            texts.contains(&"acid"),
            "Expected instrument constructor 'acid' active at beat {beat}, got {texts:?}"
        );
        assert!(!texts.contains(&"D2"), "Did not expect 'D2' at beat {beat}");
    }

    // Beat 1.0 and Beat 1.25 (tied via `~` across steps 4 and 5) -> D2
    for &beat in &[1.0, 1.25] {
        let active = graph.active_source_spans_at_beat(beat);
        let texts = slice_spans(source, &active);
        assert!(
            texts.contains(&"D2"),
            "Expected tied 'D2' active at beat {beat}, got {texts:?}"
        );
        assert!(
            !texts.contains(&"C2:4"),
            "Did not expect 'C2:4' at beat {beat}"
        );
        let d2_span = active
            .iter()
            .find(|s| &source[s.start_byte..s.end_byte] == "D2")
            .expect("Expected D2 span");
        assert!(
            d2_span.until_beat > 1.4,
            "Expected tied D2 until_beat > 1.4, got {}",
            d2_span.until_beat
        );
    }

    // Beat 1.50 -> first half of sub-step group [E2 G2] -> 'E2' (clean token without '[')
    let active_e2 = graph.active_source_spans_at_beat(1.50);
    let texts_e2 = slice_spans(source, &active_e2);
    assert!(
        texts_e2.contains(&"E2"),
        "Expected 'E2' active at beat 1.50, got {texts_e2:?}"
    );
    assert!(
        !texts_e2.contains(&"G2"),
        "Did not expect 'G2' active at beat 1.50"
    );

    // Beat 1.625 -> second half of sub-step group [E2 G2] -> 'G2' (clean token without ']')
    let active_g2 = graph.active_source_spans_at_beat(1.625);
    let texts_g2 = slice_spans(source, &active_g2);
    assert!(
        texts_g2.contains(&"G2"),
        "Expected 'G2' active at beat 1.625, got {texts_g2:?}"
    );
    assert!(
        !texts_g2.contains(&"E2"),
        "Did not expect 'E2' active at beat 1.625"
    );
}

#[test]
fn test_m20_1_five_step_polymeter_source_spans() {
    let source = "\
bpm: 128
lead = Saw(cutoff: 1200hz)

#intro 1bars {
    lead [C2 D2 Eb2 F2 G2]
}
";
    let res = compile(source);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    let expected_steps = [
        (0.00, "C2"),
        (0.25, "D2"),
        (0.50, "Eb2"),
        (0.75, "F2"),
        (1.00, "G2"),
        (1.25, "C2"),
        (1.50, "D2"),
        (1.75, "Eb2"),
    ];

    for (beat, expected_note) in expected_steps {
        let active = graph.active_source_spans_at_beat(beat);
        let texts = slice_spans(source, &active);
        assert!(
            texts.contains(&expected_note),
            "5-step polymeter at beat {beat}: expected '{expected_note}', got {texts:?}"
        );
        assert!(
            texts.contains(&"lead"),
            "5-step polymeter at beat {beat}: expected instrument 'lead', got {texts:?}"
        );
    }
}

#[test]
fn test_m20_1_named_pattern_binding_and_runtime_telemetry_frame() {
    let source = "\
bpm: 128
acid = Saw(cutoff: 800hz)
acid_riff = [C2:4 D2 ~ [E2 G2]]

#intro 1bars {
    acid acid_riff
}
";
    let res = compile(source);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    let first_onset = graph
        .events
        .iter()
        .find(|ev| ev.is_onset() && ev.target_id == "acid" && ev.time_in_beats < 1e-6)
        .expect("Expected first acid onset event at beat 0.0");

    assert_eq!(
        first_onset.source_spans.len(),
        3,
        "Expected 3 spans (step token, named pattern reference, instrument constructor), got {:?}",
        first_onset.source_spans
    );
    let onset_texts: Vec<&str> = first_onset
        .source_spans
        .iter()
        .map(|s| &source[s.start_byte..s.end_byte])
        .collect();
    assert_eq!(onset_texts, vec!["C2:4", "acid_riff", "acid"]);
    // Verify line numbers: acid is on line 2, C2:4 is on line 3, acid_riff ref is on line 6
    assert_eq!(first_onset.source_spans[0].line, 3);
    assert_eq!(first_onset.source_spans[1].line, 6);
    assert_eq!(first_onset.source_spans[2].line, 2);

    // Verify RuntimeTelemetryFrame emits active_source_spans when playing and empty when stopped
    let mut rt = AudioRuntime::new(44_100.0);
    rt.load_graph(graph, false);
    rt.play();
    rt.seek_to_beat(1.50);
    let tele_playing = rt.capture_telemetry_frame(&[], &[]);
    let tele_texts = slice_spans(source, &tele_playing.active_source_spans);
    assert!(
        tele_texts.contains(&"E2"),
        "Expected 'E2' in telemetry active_source_spans at beat 1.50, got {tele_texts:?}"
    );
    assert!(
        tele_texts.contains(&"acid_riff"),
        "Expected 'acid_riff' in telemetry active_source_spans at beat 1.50, got {tele_texts:?}"
    );
    assert!(
        tele_texts.contains(&"acid"),
        "Expected 'acid' in telemetry active_source_spans at beat 1.50, got {tele_texts:?}"
    );

    rt.stop();
    let tele_stopped = rt.capture_telemetry_frame(&[], &[]);
    assert!(
        tele_stopped.active_source_spans.is_empty(),
        "Expected empty active_source_spans when stopped"
    );
}
