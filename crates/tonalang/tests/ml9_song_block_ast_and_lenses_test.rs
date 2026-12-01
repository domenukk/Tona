//! Comprehensive test suite for ML.9:
//! Authoritative `song { }` timeline arrangement block parser, formatter,
//! and `ArrangementSlice` derivation with exact AST byte spans (`SPEC.md` §13, §14, §15, `TODO_TONALANG.md` §ML.9).

use tonalang::{
    ast::{SongClipContent, SongRow},
    compile,
    ffi_clip_derivation::{ArrangementClipBounds, ArrangementClipItem, derive_arrangement_slice},
    formatter::tona_fmt,
    parser::parse_script,
    types::ast::Statement,
};

const SPEC_EXAMPLE_1: &str = r#"// Night Drive — synthwave, 100 BPM, D minor
bpm: 100
root: D2
scale: #minor
groove: #outrun
kick  = Drum(#kick, punch: 0.8).tape(0.2)
snare = Drum(#snare, tone: 0.4).reverb(mix: 0.25)
hats  = Drum(#hat_closed, decay: 50ms)
bass  = Saw(cutoff: 300hz, decay: 180ms, glide: 30ms)
pad   = PolySynth(waveform: #pad, voices: 8, attack: 400ms, release: 1.5s).chorus(mix: 0.4)
lead  = Pulse(attack: 5ms, release: 300ms).lpf(2khz, res: 0.3).delay(time: 3/16, feedback: 0.4, mix: 0.3).reverb(mix: 0.2)
drums = Bus(kick, snare, hats).compress(ratio: 3, thresh: -14db)
space = Bus().reverb(room: 0.9)
kick.duck(bass, pad, amount: 0.7, release: 120ms)

mix {
    drums  -1db
    bass   -4db
    pad    -10db  space: -8db
    lead   -6db   space: -14db  color: #magenta
    space  -6db
}
#intro 8bars {
    pad  [Dm9:2bars  Bbmaj7:2bars  Gm9:2bars  A7sus4:2bars]
    pad.cutoff 600hz -> 3khz over 8bars
}
#verse 16bars {
    kick  [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hats  [x x x x  x x x x  x x x x  x x x x?]
    bass  [D2 _ D3 _  D2 _ D3 _  Bb1 _ Bb2 _  C2 _ C3 _]
    pad   [Dm9:2bars  Bbmaj7:2bars  Gm9:2bars  A7sus4:2bars] * 2
}
#chorus 16bars < #verse {
    lead [A4 ~ ~ ~  F4 ~ G4 ~  A4 ~ C5 ~  A4 ~ ~ _
        | G4 ~ ~ ~  E4 ~ F4 ~  G4 ~ A4 ~  E4 ~ ~ _]
    last(1bar) { snare [x x x x  x x x x  X X X X  X X X X] }
}
#break 8bars {
    pad  [Gm9:4bars  A7sus4:4bars]
    lead [D5:4bars  E5:4bars]
}
#outro 8bars < #intro {
    pad.cutoff 3khz -> 400hz over 8bars
}
song {
    #intro
    #verse
    #chorus x2
    #break
    #chorus  morph: 2bars
    #outro
    marker 57 "Last chorus"
    loop 25..41
    lead   41  #chorus  dur: 8bars  fade_out: 1beat
    hats   49  _
    lead.delay.mix  49: 0.3  57: 0.6  57.3: 0.3 #step
}
live {
    launch: 1bar
    #intro   then #verse
    #verse   then #chorus
    #chorus  x2 then #break
    #break   then #chorus
    #outro   then stop
}
"#;

#[test]
fn test_spec_example_1_song_block_parses_without_errors() {
    let ast = parse_script(SPEC_EXAMPLE_1).expect("SPEC_EXAMPLE_1 must parse cleanly");
    let song_stmt = ast.body.iter().find_map(|s| match s {
        Statement::Song(sb) => Some(sb),
        _ => None,
    });
    let sb = song_stmt.expect("Statement::Song block must be present in AST");

    assert_eq!(
        sb.rows.len(),
        11,
        "Expected 11 rows in SPEC_EXAMPLE_1 song block"
    );

    let sec_rows: Vec<_> = sb.section_rows().collect();
    assert_eq!(sec_rows[0].section_name, "intro");
    assert_eq!(sec_rows[1].section_name, "verse");
    assert_eq!(sec_rows[2].section_name, "chorus");
    assert_eq!(sec_rows[2].repeats, 2);
    assert_eq!(sec_rows[3].section_name, "break");
    assert_eq!(sec_rows[4].section_name, "chorus");
    assert!(sec_rows[4].morph.is_some());
    assert_eq!(sec_rows[4].morph.as_ref().unwrap().value, 2.0);
    assert_eq!(sec_rows[5].section_name, "outro");

    let markers: Vec<_> = sb.marker_rows().collect();
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].label, "Last chorus");
    assert_eq!(markers[0].pos.bar, 57);

    let loop_row = sb.loop_row().expect("loop region row must exist");
    assert_eq!(loop_row.start.bar, 25);
    assert_eq!(loop_row.end.bar, 41);
    assert!(loop_row.enabled);

    let trk_rows: Vec<_> = sb.track_rows().collect();
    assert_eq!(trk_rows.len(), 1);
    assert_eq!(trk_rows[0].track, "lead");
    assert_eq!(trk_rows[0].pos.bar, 41);
    assert_eq!(
        trk_rows[0].content,
        SongClipContent::SectionRef(String::from("#chorus"))
    );
    assert_eq!(trk_rows[0].dur().unwrap().value, 8.0);
    let (fade_out_dur, _) = trk_rows[0].fade_out().unwrap();
    assert_eq!(fade_out_dur.value, 1.0);
    assert_eq!(fade_out_dur.unit, "beat");

    let rest_rows: Vec<_> = sb.rest_rows().collect();
    assert_eq!(rest_rows.len(), 1);
    assert_eq!(rest_rows[0].track, "hats");
    assert_eq!(rest_rows[0].pos.bar, 49);

    let lanes: Vec<_> = sb.automation_lane_rows().collect();
    assert_eq!(lanes.len(), 1);
    assert_eq!(lanes[0].target, "lead.delay.mix");
    assert_eq!(lanes[0].points.len(), 3);
    assert_eq!(lanes[0].points[0].pos.bar, 49);
    assert_eq!(lanes[0].points[0].value.num, Some(0.3));
    assert_eq!(lanes[0].points[1].pos.bar, 57);
    assert_eq!(lanes[0].points[1].value.num, Some(0.6));
    assert_eq!(lanes[0].points[2].pos.bar, 57);
    assert_eq!(lanes[0].points[2].pos.beat, Some(3));
    assert_eq!(lanes[0].points[2].value.num, Some(0.3));
    assert_eq!(lanes[0].points[2].curve.as_deref(), Some("#step"));
}

#[test]
fn test_song_block_tona_fmt_idempotence() {
    let formatted = tona_fmt(SPEC_EXAMPLE_1);
    let reformatted = tona_fmt(&formatted);
    assert_eq!(
        formatted, reformatted,
        "tona_fmt on SPEC_EXAMPLE_1 must be strictly idempotent"
    );

    let dirty_song = r#"// dirty song
song {
#intro
#verse x2
49 #chorus
marker 33 "Vocals in"
loop 49..57
bass 17 #verse from: 2beats
lead 49 _
vox 33 "vox_take3.wav" dur: 8bars fade_in: 10ms gain: -2db
lead.cutoff 49: 400hz 57: 4khz 61: 4khz #step
bpm 65: 132 #step
}
"#;
    let fmt1 = tona_fmt(dirty_song);
    let fmt2 = tona_fmt(&fmt1);
    assert_eq!(
        fmt1, fmt2,
        "tona_fmt on custom song block must be strictly idempotent"
    );
    assert!(
        fmt1.contains("bass  17  #verse           from: 2beats"),
        "{fmt1}"
    );
    assert!(
        fmt1.contains("vox   33  \"vox_take3.wav\"  dur: 8bars  fade_in: 10ms  gain: -2db"),
        "{fmt1}"
    );
    assert!(fmt1.contains("lead  49  _"));
}

#[test]
fn test_arrangement_slice_derivation_from_song_block() {
    let ast = parse_script(SPEC_EXAMPLE_1).expect("parse_script");
    let slice = derive_arrangement_slice(SPEC_EXAMPLE_1, &ast);

    assert!(slice.has_song_block);
    assert!(slice.block_span.is_some());

    // 1. Clips: check explicit lead track clip
    let lead_clip = slice
        .clips
        .iter()
        .find(|c| c.track_id == "lead" && (c.start_bar - 41.0).abs() < 1e-6)
        .expect("lead clip at bar 41 must exist");
    assert_eq!(lead_clip.start_bar, 41.0);
    assert_eq!(lead_clip.start_beat, 160.0); // (41 - 1) * 4 = 160
    assert_eq!(lead_clip.length_bars, 8.0);
    assert_eq!(lead_clip.length_beats, 32.0); // 8 * 4 = 32
    assert_eq!(lead_clip.fade_out_beats, 1.0); // 1beat = 1 beat
    assert!(!lead_clip.is_rest);

    // 2. Rest row: hats 49 _
    let hats_rest = slice
        .clips
        .iter()
        .find(|c| c.track_id == "hats" && (c.start_bar - 49.0).abs() < 1e-6)
        .expect("hats rest at bar 49 must exist");
    assert_eq!(hats_rest.start_bar, 49.0);
    assert_eq!(hats_rest.start_beat, 192.0); // (49 - 1) * 4 = 192
    assert!(hats_rest.is_rest);

    // 3. Marker: marker 57 "Last chorus"
    let marker = slice
        .markers
        .iter()
        .find(|m| m.label == "Last chorus")
        .expect("marker Last chorus must exist");
    assert_eq!(marker.start_bar, 57.0);
    assert_eq!(marker.start_beat, 224.0); // (57 - 1) * 4 = 224

    // 4. Loop brace: loop 25..41
    let brace = slice.loop_brace.as_ref().expect("loop brace must exist");
    assert_eq!(brace.start_bar, 25.0);
    assert_eq!(brace.start_beat, 96.0); // (25 - 1) * 4 = 96
    assert_eq!(brace.end_bar, 41.0);
    assert_eq!(brace.end_beat, 160.0); // (41 - 1) * 4 = 160
    assert!(brace.enabled);

    // 5. Automation lane: lead.delay.mix
    let lane = slice
        .automation_lanes
        .iter()
        .find(|l| l.target == "lead.delay.mix")
        .expect("automation lane lead.delay.mix must exist");
    assert_eq!(lane.points.len(), 3);
    assert_eq!(lane.points[0].pos_bar, 49.0);
    assert_eq!(lane.points[0].pos_beat, 192.0);
    assert_eq!(lane.points[0].value_num, Some(0.3));

    assert_eq!(lane.points[1].pos_bar, 57.0);
    assert_eq!(lane.points[1].pos_beat, 224.0);
    assert_eq!(lane.points[1].value_num, Some(0.6));

    assert_eq!(lane.points[2].pos_bar, 57.5);
    assert_eq!(lane.points[2].pos_beat, 226.0); // bar 57 beat 3 in 4/4 is 224 + 2 = 226
    assert_eq!(lane.points[2].value_num, Some(0.3));
    assert_eq!(lane.points[2].curve.as_deref(), Some("#step"));
}

#[test]
fn test_deprecated_arrangement_alias_emits_warning() {
    let source = r"
bpm: 120
kick = Drum(#kick)
#intro 8bars {
    kick [X _ _ _]
}
arrangement {
    #intro
    kick 1 #intro
}
";
    let res = compile(source);
    let has_removed_error = res
        .diagnostics
        .iter()
        .any(|d| d.message.contains("'arrangement { }' is removed") && d.severity == "error");
    assert!(
        has_removed_error,
        "Expected RemovedSpelling error for 'arrangement {{ }}', got: {:?}",
        res.diagnostics
    );

    let ast = res
        .ast
        .expect("AST must still be recovered with deprecated arrangement alias");
    let has_song = ast.body.iter().any(|s| matches!(s, Statement::Song(_)));
    assert!(
        has_song,
        "Statement::Song must be constructed for deprecated arrangement alias"
    );
}

#[test]
fn test_arrangement_slice_fallback_when_song_omitted() {
    let source = r"
bpm: 120
kick = Drum(#kick)
lead = Pulse()
#intro 8bars {
    kick [X _ _ _]
}
#verse 16bars {
    kick [X _ _ _]
    lead [C4 ~ ~ ~]
}
#outro 8bars {
    lead [C4 ~ ~ ~]
}
";
    let ast = parse_script(source).expect("parse_script");
    let slice = derive_arrangement_slice(source, &ast);

    assert!(
        !slice.has_song_block,
        "has_song_block must be false when song block omitted"
    );
    assert_eq!(slice.sections.len(), 3);

    // Section 1: Intro (8 bars)
    assert_eq!(slice.sections[0].section_name, "intro");
    assert_eq!(slice.sections[0].start_bar, 1.0);
    assert_eq!(slice.sections[0].start_beat, 0.0);
    assert_eq!(slice.sections[0].length_bars, 8.0);
    assert_eq!(slice.sections[0].length_beats, 32.0);

    // Section 2: Verse (16 bars)
    assert_eq!(slice.sections[1].section_name, "verse");
    assert_eq!(slice.sections[1].start_bar, 9.0);
    assert_eq!(slice.sections[1].start_beat, 32.0);
    assert_eq!(slice.sections[1].length_bars, 16.0);
    assert_eq!(slice.sections[1].length_beats, 64.0);

    // Section 3: Outro (8 bars)
    assert_eq!(slice.sections[2].section_name, "outro");
    assert_eq!(slice.sections[2].start_bar, 25.0);
    assert_eq!(slice.sections[2].start_beat, 96.0);
    assert_eq!(slice.sections[2].length_bars, 8.0);
    assert_eq!(slice.sections[2].length_beats, 32.0);

    // Check clips generated for active instruments
    assert!(
        !slice.clips.is_empty(),
        "expected non-empty arrangement clips"
    );
    let intro_kick = slice
        .clips
        .iter()
        .find(|c| c.track_id == "kick" && c.start_bar == 1.0);
    assert!(intro_kick.is_some(), "kick clip must be present for intro");
    let verse_lead = slice
        .clips
        .iter()
        .find(|c| c.track_id == "lead" && c.start_bar == 9.0);
    assert!(verse_lead.is_some(), "lead clip must be present for verse");
}

#[test]
fn test_exact_byte_spans_for_song_rows_and_properties() {
    let source = r#"song {
    lead   41  #chorus  dur: 8bars  fade_out: 1beat
    hats   49  _
    marker 57 "Last chorus"
    loop   25..41
    lead.delay.mix  49: 0.3  57: 0.6  57.3: 0.3 #step
}"#;

    let ast = parse_script(source).expect("parse_script");
    let sb = ast
        .body
        .iter()
        .find_map(|s| match s {
            Statement::Song(b) => Some(b),
            _ => None,
        })
        .expect("SongBlock");

    assert!(sb.span.is_some());
    let (b_start, b_end) = sb.span.unwrap();
    assert_eq!(&source[b_start..b_end], source);

    for row in &sb.rows {
        assert!(row.span().is_some());
        let (s, e) = row.span().unwrap();
        assert!(s < e);
        assert!(e <= source.len());
        let row_text = &source[s..e];
        match row {
            SongRow::Track(t) => {
                assert!(row_text.starts_with("lead"));
                for p in &t.props {
                    assert!(p.span.is_some());
                    let (ps, pe) = p.span.unwrap();
                    let prop_text = &source[ps..pe];
                    assert!(prop_text.starts_with("dur:") || prop_text.starts_with("fade_out:"));
                }
            }
            SongRow::Rest(_) => assert!(row_text.starts_with("hats")),
            SongRow::Marker(_) => assert!(row_text.starts_with("marker")),
            SongRow::Loop(_) => assert!(row_text.starts_with("loop")),
            SongRow::Automation(_) => assert!(row_text.starts_with("lead.delay.mix")),
            SongRow::Section(_) => {}
        }
    }
}

#[test]
fn test_positioned_section_rows_and_repeats() {
    let source = r"
bpm: 120
#verse 8bars {
    kick [X _ _ _]
}
#chorus 8bars {
    lead [C4 ~ ~ ~]
}
song {
    #verse x2
    17 #chorus dur: 16bars morph: 2bars
    33 #verse
}
";
    let ast = parse_script(source).expect("parse_script");
    let slice = derive_arrangement_slice(source, &ast);

    assert_eq!(slice.sections.len(), 3);
    // #verse x2 starting at bar 1, length 8 bars * 2 repeats = 16 bars total
    assert_eq!(slice.sections[0].start_bar, 1.0);
    assert_eq!(slice.sections[0].repeats, 2);
    assert_eq!(slice.sections[0].length_bars, 8.0);

    // 17 #chorus positioned explicitly at bar 17
    assert_eq!(slice.sections[1].start_bar, 17.0);
    assert_eq!(slice.sections[1].length_bars, 16.0);
    assert_eq!(slice.sections[1].morph_bars, Some(2.0));

    // 33 #verse follows at bar 17 + 16 = 33
    assert_eq!(slice.sections[2].start_bar, 33.0);
}

#[test]
fn test_edge_case_clip_properties_warp_bpm_pitch_reverse() {
    let source = r#"song {
    vox 33 "sample.wav" dur: 8bars warp: #complex bpm: 128 pitch: +2semitones reverse mute gain: -3db color: #teal
}"#;
    let ast = parse_script(source).expect("parse_script");
    let slice = derive_arrangement_slice(source, &ast);

    let vox = slice
        .clips
        .iter()
        .find(|c| c.track_id == "vox")
        .expect("vox clip");
    assert_eq!(vox.warp.as_deref(), Some("#complex"));
    assert_eq!(vox.bpm, Some(128.0));
    assert_eq!(vox.pitch.as_deref(), Some("+2"));
    assert!(vox.reverse);
    assert!(vox.is_muted);
    assert_eq!(vox.gain_db, -3.0);
    assert_eq!(vox.color.as_deref(), Some("#teal"));
}

#[test]
fn test_arrangement_clip_bounds_construction_and_serde() {
    let bounds = ArrangementClipBounds {
        start_bar: 1.0,
        start_beat: 4.0,
        length_bars: 8.0,
        length_beats: 32.0,
    };
    let clip = ArrangementClipItem::new(
        String::from("test_clip"),
        String::from("synth"),
        String::from("Lead Synth"),
        SongClipContent::SectionRef(String::from("chorus")),
        bounds,
    );
    assert_eq!(clip.start_bar, 1.0);
    assert_eq!(clip.start_beat, 4.0);
    assert_eq!(clip.length_bars, 8.0);
    assert_eq!(clip.length_beats, 32.0);
    assert_eq!(clip.loop_length_bars, 8.0);

    let json = serde_json::to_string(&bounds).expect("serialize bounds");
    let deserialized: ArrangementClipBounds =
        serde_json::from_str(&json).expect("deserialize bounds");
    assert_eq!(bounds, deserialized);
}
