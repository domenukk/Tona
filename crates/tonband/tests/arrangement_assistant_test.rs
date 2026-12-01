#![cfg(feature = "all_modules")]
use tonband::{
    data_model::arranger::{ArrangerState, Clip, ClipData, WarpMode},
    dsp::arrangement_assistant::{SectionType, suggest_arrangement},
};

#[test]
fn test_suggest_arrangement() {
    let mut state = ArrangerState::default();

    // Add some clips to create density variations

    // Bar 2-6: Verse (medium density)
    for i in 0..4 {
        state.clips.push(Clip {
            start_beat: 8.0 + f64::from(i) * 4.0,
            length_beats: 4.0,
            start_bar: 2 + i,
            length_bars: 1,
            track_target: 1,
            data: ClipData::Pattern(1),
            preset_override: None,
            detected_bpm: None,
            target_duration_beats: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            warp_mode: WarpMode::default(),
            warp_markers: vec![],
            pitch_curve: None,
            length_override: None,
            dynamic_length_variations: vec![],
        });
    }

    // Bar 6-10: Chorus (high density)
    for i in 0..4 {
        for t in 0..3 {
            // 3 tracks active
            state.clips.push(Clip {
                start_beat: 24.0 + f64::from(i) * 4.0,
                length_beats: 4.0,
                start_bar: 6 + i,
                length_bars: 1,
                track_target: t,
                data: ClipData::Pattern(2),
                preset_override: None,
                detected_bpm: None,
                target_duration_beats: None,
                fade_in_beats: 0.0,
                fade_out_beats: 0.0,
                warp_mode: WarpMode::default(),
                warp_markers: vec![],
                pitch_curve: None,
                length_override: None,
                dynamic_length_variations: vec![],
            });
        }
    }

    let suggestions = suggest_arrangement(&state);

    assert_ne!(suggestions.len(), 0);

    let mut has_intro = false;
    let mut has_verse = false;
    let mut has_chorus = false;

    for suggestion in suggestions {
        match suggestion.section_type {
            SectionType::Intro => has_intro = true,
            SectionType::Verse => has_verse = true,
            SectionType::Chorus => has_chorus = true,
            _ => {}
        }
    }

    assert!(has_intro, "Missing Intro suggestion");
    assert!(has_verse, "Missing Verse suggestion");
    assert!(has_chorus, "Missing Chorus suggestion");
}
