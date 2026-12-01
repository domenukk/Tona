//! Integration tests for `ML.56`:
//! Full `SPEC.md` §12–§16 & Part III Examples Remediation, Video/Shader Schedule & Stem Wiring,
//! `live { }` State Machine, Perceptual Automation Interpolation, & Non-Hardcoded Analysis/Harmony.

use tonalang::{
    analysis::{
        AudioAnalyzer,
        listening::{
            ListeningInputs, findings::FindingKind,
            harmony::find_section_harmonic_rhythm_mismatches, meter::silent_track,
            notes::extract_parts, report::build_listening_report,
        },
    },
    automation_shape::AutomationShape,
    compile,
    evaluator::{
        Evaluator,
        bounce::bounce_in_place,
        live::{LivePlaybackStatus, LiveTransition},
    },
    types::{
        DiagnosticCode,
        constants::{EVENT_NOTE_ON, SEVERITY_ERROR, SEVERITY_WARNING},
    },
    video_timeline::{VideoSceneSource, VideoTrackSchedule, VideoTransitionStyle},
};

const SPEC_ACID_AND_BREAKS: &str = r"
bpm: 132
root: F#1
scale: #phrygian
kick  = Drum(#kick, decay: 220ms).tape(0.25)
snare = Drum(#snare).reverb(0.18)
hats  = Drum(#hat_closed, decay: 50ms)
bass  = Saw(cutoff: 420hz, res: 0.65).tape(0.22)
keys  = PolySynth(waveform: #pad, cutoff: 1.8khz).chorus(0.45hz).reverb(0.35)
#intro 4bars {
    kick [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    hats [_ _ x _  _ _ x _  _ _ x _  _ _ x o]
    keys [i:2bars  iv:2bars]
}
#drop 8bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ o]
    hats  [x o x o  x o x o  x o x o  x o X o]
    bass  [F#1 ~ _ F#1  G1 _ F#1 _  F#1 ~ _ A1  G1 _ E1 _]
    keys  [F#m9:2bars  Gmaj7:2bars  Em9:2bars  F#m9:2bars]
    kick.duck(bass, keys, amount: 0.8, release: 90ms)
    keys.cutoff 800hz -> 3.2khz over 8bars
    last(1bar) { snare.roll(16, vel: 0.3 -> 1.0) }
}
";

const SPEC_EXAMPLE_1_NIGHT_DRIVE: &str = r#"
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
    pad   [Dm9:2bars  Bbmaj7:2bars  Gm9:2bars  A7sus4:2bars]
}
#chorus 16bars < #verse {
    lead [A4 ~ ~ ~  F4 ~ G4 ~  A4 ~ C5 ~  A4 ~ ~ _
          G4 ~ ~ ~  E4 ~ F4 ~  G4 ~ A4 ~  E4 ~ ~ _]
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

const SPEC_EXAMPLE_2_DUST_AND_VINYL: &str = r#"
bpm: 88
root: F1
scale: #minor
swing: 0.22
brk   = Sample("breaks/think.wav").slice(16, choke: true).saturate(0.3)
sub   = Sine(decay: 400ms)
keys  = PolySynth(waveform: #tine_piano, voices: 6).tremolo(rate: 1/8).lofi()
vinyl = Audio().hpf(200hz)
vox   = Audio(warp: #complex).compress(ratio: 3).reverb(mix: 0.15)
brk.duck(sub, amount: 0.5, release: 60ms)

mix {
    brk    -3db
    sub    -6db
    keys   -9db   pan: -0.2
    vinyl  -18db
    vox    -4db
}
#intro 4bars {
    vinyl "vinyl_crackle.wav"
    keys  [Fm9:2bars  Db9:2bars]
}
#verse 16bars {
    brk  [0 _ 2 _  4 _ 2 3  0 _ 2 _  4 _ 6.rev 7]
    sub  [1 ~ ~ _  _ _ _ _  b6 ~ ~ _  b7 ~ _ _]
    keys [Fm9:2bars  Db9:2bars] * 4
    every(4bars) { brk [0 _ 2 _  4 _ 2 3  12 13 14 15  12(pitch: +5semitones) 13 14 15] }
}
#hook 8bars < #verse {
    vinyl "vinyl_crackle.wav"
    keys.tremolo.depth 0.2 -> 0.6 over 8bars
}
song {
    #intro
    #verse
    #hook
    #verse
    #hook x2
    vox    5   "verse1_take2.wav"  bpm: 90  fade_in: 20ms  fade_out: 200ms
    vox    21  "hook_take5.wav"    loop: 4bars  dur: 8bars
    vox    45  "hook_take5.wav"    loop: 4bars  dur: 16bars  gain: -1db
    vinyl  21  _
}
"#;

const SPEC_EXAMPLE_3_PULSE_FIELD: &str = r"
bpm: 130
root: A1
scale: #minor
kick    = Drum(#kick, punch: 0.9, decay: 300ms).saturate(0.2)
hats    = Drum(#hat_closed, decay: 40ms)
acid    = Saw(decay: 200ms).lpf(800hz, res: 0.8, type: #diode).distortion(#tube, 0.3)
visuals = VideoOut(theme: #ultraviolet, bloom: 0.5, width: 1920, height: 1080)
kick.duck(acid, amount: 0.6, release: 90ms)
kick.env(release: 150ms) * 0.6 -> visuals.bloom

fn rings(p, t) {
    let d = sd_ring(p.kaleido(6), 0.3 + kick.env * 0.25, 0.01 + hats.flux * 0.02)
    glow(d, 0.02, 1.5) * palette(length(p) - t * 0.1) + starfield(p, t) * acid.rms
}
#intro 16bars {
    kick    [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hats    [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    visuals #minimal_spline
}
#drive 32bars {
    kick    [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hats    [x x x x  x x x x  x x x x  x x X x]
    acid    [A1 A2 _ A1  C2 _ A1 G2  _ A1 E2 _  A1 _ G1 A2]
    acid.lpf.cutoff 300hz -> 3khz over 32bars
    visuals rings
}
#break 8bars {
    acid    [A1:4  _ _ _ _  C2:4  _ _ _ _]
    visuals #neon_tunnel
    visuals.speed 0.5 -> 1.5 over 8bars
}
song {
    #intro
    #drive
    #break
    #drive
    visuals  49  #neon_tunnel  fade_in: 2beats  transition: #portal
    visuals  57  rings         fade_in: 4beats
    visuals.zoom  57: 1  89: 2.5
}
";

#[test]
fn test_ml56_example1_night_drive_lead_preserved_across_all_choruses_and_morphed() {
    let res = compile(SPEC_EXAMPLE_1_NIGHT_DRIVE);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics on Night Drive: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Night Drive compiled graph");

    let lead_notes_in = |start: f64, end: f64| -> usize {
        graph
            .events
            .iter()
            .filter(|e| {
                e.target_id == "lead"
                    && e.event_type == EVENT_NOTE_ON
                    && e.time_in_beats >= start - 1e-6
                    && e.time_in_beats < end - 1e-6
            })
            .count()
    };

    // Chorus 1 (bars 25..41 = beats 96..160) must play lead!
    assert!(
        lead_notes_in(96.0, 160.0) > 0,
        "lead must play in first #chorus (bars 25..41, beats 96..160)"
    );
    // Chorus 2 (bars 41..57 = beats 160..224) is overridden by `lead 41 #chorus dur: 8bars fade_out: 1beat`
    assert!(
        lead_notes_in(160.0, 192.0) > 0,
        "lead must play in first 8 bars of second #chorus (bars 41..49, beats 160..192)"
    );
    assert_eq!(
        lead_notes_in(192.0, 224.0),
        0,
        "lead must be trimmed to 8 bars in second #chorus (silent in beats 192..224)"
    );
    // Chorus 3 (`#chorus morph: 2bars`, bars 65..81 = beats 256..320) must also play lead!
    assert!(
        lead_notes_in(256.0, 320.0) > 0,
        "lead must play in third #chorus (bars 65..81, beats 256..320)"
    );

    // `#chorus morph: 2bars` blends incoming #chorus tracks (kick/hats/bass) into the last 2 bars of #break (beats 248..256)
    let morphed_chorus_in_window = graph.events.iter().any(|e| {
        (e.target_id == "kick" || e.target_id == "hats" || e.target_id == "bass")
            && e.event_type == EVENT_NOTE_ON
            && e.time_in_beats >= 248.0 - 1e-6
            && e.time_in_beats < 256.0 - 1e-6
    });
    assert!(
        morphed_chorus_in_window,
        "Expected `#chorus morph: 2bars` to crossfade incoming #chorus events into morph window [248, 256)"
    );
}

#[test]
fn test_ml56_song_pattern_rows_overlaps_bpm_bar1_and_single_point_lane() {
    // 1. Track row with pattern identifier (`SongClipContent::PatternOrFn`) and section row props
    let pat_script = r"
bpm: 120
bass = Saw()
riff = [C2 _ G2 _  C2 _ Bb2 _]
#intro 4bars {
    bass [C2:4bars]
}
song {
    #intro gain: -3db
    bass 5 riff dur: 2bars
}
";
    let pat_res = compile(pat_script);
    assert!(
        pat_res.diagnostics.is_empty(),
        "Pattern track row should compile cleanly: {:?}",
        pat_res.diagnostics
    );
    let pat_graph = pat_res.graph.expect("pat_graph");
    let riff_notes: Vec<_> = pat_graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "bass" && e.event_type == EVENT_NOTE_ON && e.time_in_beats >= 16.0
        })
        .collect();
    assert!(
        riff_notes.len() >= 4,
        "Expected `bass 5 riff dur: 2bars` to schedule riff pattern notes starting at beat 16, got {}",
        riff_notes.len()
    );

    // 2. Overlapping explicit track rows on the same track emit SEVERITY_ERROR
    let overlap_trk = r"
bpm: 120
bass = Saw()
#a 4bars { bass [C2:4bars] }
song {
    bass 1 #a dur: 4bars
    bass 3 #a dur: 4bars
}
";
    let ov_res = compile(overlap_trk);
    assert!(
        ov_res
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("Overlapping track rows")),
        "Expected SEVERITY_ERROR for overlapping track rows, got: {:?}",
        ov_res.diagnostics
    );

    // 3. Overlapping positioned section row without morph: emits SEVERITY_ERROR
    let overlap_sec = r"
bpm: 120
bass = Saw()
#a 8bars { bass [C2:8bars] }
#b 4bars { bass [G2:4bars] }
song {
    #a
    5 #b
}
";
    let ov_sec_res = compile(overlap_sec);
    assert!(
        ov_sec_res
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("Overlapping section row")),
        "Expected SEVERITY_ERROR for overlapping section row without morph:, got: {:?}",
        ov_sec_res.diagnostics
    );

    // 4. bpm lane at bar 1 disagreeing with song bpm emits SEVERITY_ERROR
    let bad_bpm_lane = r"
bpm: 120
kick = Drum(#kick)
#a 4bars { kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _] }
song {
    #a
    bpm 1: 140  5: 150
}
";
    let bad_bpm_res = compile(bad_bpm_lane);
    assert!(
        bad_bpm_res
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("bpm lane value at bar 1")),
        "Expected SEVERITY_ERROR for bpm lane mismatch at bar 1, got: {:?}",
        bad_bpm_res.diagnostics
    );

    // 5. Single-point lane overlapping a section ramp emits warning and overrides from that beat
    let single_pt_lane = r"
bpm: 120
lead = Saw()
#a 8bars {
    lead.cutoff 400hz -> 4khz over 8bars
}
song {
    #a
    lead.cutoff 5: 1khz #step
}
";
    let sp_res = compile(single_pt_lane);
    assert!(
        sp_res
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_WARNING && d.message.contains("Overlapping automation")),
        "Expected Overlapping automation warning for single-point lane, got: {:?}",
        sp_res.diagnostics
    );
    let sp_graph = sp_res.graph.expect("sp_graph");
    assert_eq!(sp_graph.param_at_beat("lead", "cutoff", 20.0), Some(1000.0));
}

#[test]
fn test_ml56_example2_dust_and_vinyl_audio_tracks_and_sampler_slice() {
    let res = compile(SPEC_EXAMPLE_2_DUST_AND_VINYL);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics on Dust and Vinyl: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Dust and Vinyl compiled graph");

    // 1. brk node has slice_count = 16 and choke_group = 1 (clip_choke = true)
    let brk_node = graph.nodes.get("brk").expect("brk node");
    assert_eq!(
        brk_node.params.get("slice_count").and_then(|v| v.as_u64()),
        Some(16)
    );
    assert_eq!(
        brk_node.params.get("choke_group").and_then(|v| v.as_u64()),
        Some(1)
    );

    // 2. vinyl plays in #intro (beat 0.0), is silenced at bar 21 (beat 80.0) by `vinyl 21 _`,
    // and plays in `#hook x2` (beats 176.0 and 208.0)
    let vinyl_times: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "vinyl" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .collect();
    assert!(
        vinyl_times.contains(&0.0),
        "vinyl must play in #intro at beat 0.0: {vinyl_times:?}"
    );
    assert!(
        !vinyl_times.iter().any(|&t| (t - 80.0).abs() < 1e-4),
        "vinyl must be silenced at bar 21 (beat 80.0) by `vinyl 21 _`: {vinyl_times:?}"
    );
    assert!(
        vinyl_times.iter().any(|&t| (t - 176.0).abs() < 1e-4),
        "vinyl must play in second #hook at bar 45 (beat 176.0): {vinyl_times:?}"
    );

    // 3. vox events have duration_beats, bpm, playback_rate, and loop
    let vox_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "vox" && e.event_type == EVENT_NOTE_ON)
        .collect();
    assert_eq!(vox_events.len(), 3);
    // Bundled `assets/samples/verse1_take2.wav` is 3.0s -> 4.5 beats at source `bpm: 90`.
    assert_eq!(
        vox_events[0]
            .params
            .get("duration_beats")
            .and_then(|v| v.as_f64()),
        Some(4.5)
    );
    assert!(vox_events[0].params.contains_key("playback_rate"));
    assert_eq!(
        vox_events[1].params.get("loop").and_then(|v| v.as_f64()),
        Some(16.0)
    );
    assert_eq!(
        vox_events[1]
            .params
            .get("duration_beats")
            .and_then(|v| v.as_f64()),
        Some(32.0)
    );

    // 4. Test `.slice(#transients)` and `.slice([0.0, 0.25, 0.5, 0.75])` and `Looper` target
    let slice_modes = r#"
s_trans   = Sample("breaks/think.wav").slice(#transients)
s_expl    = Sample("breaks/think.wav").slice([0.0, 0.25, 0.5, 0.75])
my_looper = Looper(bars: 2).slice(4, choke: true)
#a 2bars {
    s_trans [0 1 2 3]
    s_expl  [0 1 2 3]
    my_looper.record()
}
"#;
    let sm_res = compile(slice_modes);
    assert!(sm_res.diagnostics.is_empty(), "{:?}", sm_res.diagnostics);
    let sm_graph = sm_res.graph.expect("sm_graph");
    assert_eq!(
        sm_graph
            .nodes
            .get("s_trans")
            .unwrap()
            .params
            .get("clip_slice_mode")
            .and_then(|v| v.as_str()),
        Some("transients")
    );
    assert_eq!(
        sm_graph
            .nodes
            .get("s_expl")
            .unwrap()
            .params
            .get("clip_slice_mode")
            .and_then(|v| v.as_str()),
        Some("explicit")
    );
    assert_eq!(
        sm_graph
            .nodes
            .get("my_looper")
            .unwrap()
            .params
            .get("slice_count")
            .and_then(|v| v.as_u64()),
        Some(4),
        "Looper must be recognized by is_sampler_node and accept .slice(4, choke: true)"
    );
}

#[test]
fn test_ml56_perceptual_automation_shape_log_hz_for_all_curves_and_freq_params() {
    let geo_mid = 400.0_f32 * (4000.0_f32 / 400.0_f32).powf(0.5); // ~1264.911 Hz
    for param in [
        "cutoff",
        "lpf_cutoff",
        "hpf_cutoff",
        "freq",
        "frequency",
        "rate",
        "center",
        "low_freq",
        "mid_freq",
        "high_freq",
    ] {
        for shape in [
            AutomationShape::SCurve,
            AutomationShape::Linear,
            AutomationShape::Sine,
        ] {
            let mid = shape.value_at(400.0, 4000.0, 0.5, param);
            assert!(
                (mid - geo_mid).abs() < 1.0,
                "Expected log-Hz midpoint ~{geo_mid} for {shape:?} on `{param}`, got {mid}"
            );
        }
        // Exponential and EaseIn at p = 0.5 have shaped = 0.25 -> 400 * 10^0.25 ~= 711.31 Hz
        let expected_ease_in = 400.0_f32 * 10.0_f32.powf(0.25);
        let exp_mid = AutomationShape::Exponential.value_at(400.0, 4000.0, 0.5, param);
        assert!(
            (exp_mid - expected_ease_in).abs() < 1.0,
            "Exponential on `{param}` must curve below log-linear midpoint: expected {expected_ease_in}, got {exp_mid}"
        );
        let ease_in_mid = AutomationShape::EaseIn.value_at(400.0, 4000.0, 0.5, param);
        assert!(
            (ease_in_mid - expected_ease_in).abs() < 1.0,
            "EaseIn on `{param}` must interpolate in log-Hz: expected {expected_ease_in}, got {ease_in_mid}"
        );
    }
}

#[test]
fn test_ml56_example3_pulse_field_video_schedule_shader_compilation_and_helper_stems() {
    let res = compile(SPEC_EXAMPLE_3_PULSE_FIELD);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics on Pulse Field: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Pulse Field compiled graph");

    let schedule = VideoTrackSchedule::from_compiled_graph(&graph, "visuals")
        .expect("video_schedule on visuals");
    assert_eq!(
        schedule.entries.len(),
        4,
        "Expected 4 video entries (#intro, #drive, #break override at 49, #drive override at 57): {:?}",
        schedule.entries
    );
    assert_eq!(schedule.entries[0].start_beat, 0.0);
    assert_eq!(
        schedule.entries[0].source,
        VideoSceneSource::BuiltinScene("#minimal_spline".to_string())
    );
    assert_eq!(schedule.entries[1].start_beat, 64.0);
    assert_eq!(
        schedule.entries[1].source,
        VideoSceneSource::ShaderFunction("rings".to_string())
    );
    assert_eq!(schedule.entries[2].start_beat, 192.0);
    assert_eq!(
        schedule.entries[2].source,
        VideoSceneSource::BuiltinScene("#neon_tunnel".to_string())
    );
    assert_eq!(schedule.entries[2].fade_in_beats, 2.0);
    assert_eq!(schedule.entries[2].transition, VideoTransitionStyle::Portal);
    assert_eq!(schedule.entries[3].start_beat, 224.0);
    assert_eq!(
        schedule.entries[3].source,
        VideoSceneSource::ShaderFunction("rings".to_string())
    );
    assert_eq!(schedule.entries[3].fade_in_beats, 4.0);

    // Verify `rings` shader was compiled into `custom_wgsl` and wired `kick`, `hats`, and `acid` stems
    let viz_node = graph.nodes.get("visuals").expect("visuals node");
    let wgsl = viz_node
        .params
        .get("custom_wgsl")
        .and_then(|v| v.as_str())
        .expect("custom_wgsl must be attached when shader is referenced in section/song");
    assert!(wgsl.contains(".envelope") && wgsl.contains(".spectral_flux") && wgsl.contains(".rms"));

    for expected_stem_src in ["kick", "hats", "acid"] {
        assert!(
            graph.connections.iter().any(|c| {
                c.source_id == expected_stem_src
                    && c.target_id == "visuals"
                    && c.target_param
                        .as_deref()
                        .is_some_and(|p| p.starts_with("stem_"))
            }),
            "Expected stem connection `{expected_stem_src} -> visuals`, connections: {:?}",
            graph.connections
        );
    }

    // Verify helper function stem discovery and strict `let` before assignment in shaders
    let helper_stem_script = r"
kick = Drum(#kick)
fn ring_radius() {
    0.3 + kick.env * 0.25
}
fn my_shader(p, t) {
    let r = ring_radius()
    vec3(length(p) - r)
}
visuals = VideoOut(shader: my_shader)
";
    let hs_res = compile(helper_stem_script);
    assert!(hs_res.diagnostics.is_empty(), "{:?}", hs_res.diagnostics);
    let hs_graph = hs_res.graph.expect("hs_graph");
    assert!(
        hs_graph
            .connections
            .iter()
            .any(|c| c.source_id == "kick" && c.target_id == "visuals"),
        "Stem inside helper function `ring_radius` must be auto-wired to `visuals`"
    );

    let undeclared_assign_shader = r"
fn bad_shader(p, t) {
    undeclared_var = 0.5
    vec3(undeclared_var)
}
visuals = VideoOut(shader: bad_shader)
";
    let ua_res = compile(undeclared_assign_shader);
    assert!(
        ua_res
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("undeclared variable")),
        "Assignment to undeclared variable in shader must fail with SEVERITY_ERROR: {:?}",
        ua_res.diagnostics
    );
}

#[test]
fn test_ml56_section_extension_subwindow_vel_snare_roll_and_bounce() {
    // 1. Acid & Breaks Sketch: `last(1bar) { snare.roll(16, vel: 0.3 -> 1.0) }` stays within #drop (beats 0..48)
    let ab_res = compile(SPEC_ACID_AND_BREAKS);
    assert!(ab_res.diagnostics.is_empty(), "{:?}", ab_res.diagnostics);
    let ab_graph = ab_res.graph.expect("Acid & Breaks graph");
    assert_eq!(ab_graph.loop_length_beats, 48.0);
    let roll_notes: Vec<_> = ab_graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "snare" && e.event_type == EVENT_NOTE_ON && e.time_in_beats >= 44.0
        })
        .collect();
    assert_eq!(
        roll_notes.len(),
        16,
        "Expected 16 snare roll hits in last(1bar) [44.0, 48.0)"
    );
    let first_vel = roll_notes
        .first()
        .and_then(|e| e.params.get("velocity"))
        .and_then(|v| v.as_f64())
        .unwrap();
    let last_vel = roll_notes
        .last()
        .and_then(|e| e.params.get("velocity"))
        .and_then(|v| v.as_f64())
        .unwrap();
    assert!((first_vel - 0.3).abs() < 1e-3, "first_vel={first_vel}");
    assert!((last_vel - 1.0).abs() < 1e-3, "last_vel={last_vel}");

    // 2. `.vel(0.3 -> 1.0)` inside a later section or `last(1bar)` does not mutate earlier sections
    let scoped_vel = r"
bpm: 120
snare = Drum(#snare)
#intro 2bars {
    snare [X _ _ _  X _ _ _  X _ _ _  X _ _ _] * 2
}
#drop 2bars {
    snare [X _ _ _  X _ _ _  X _ _ _  X _ _ _] * 2
    last(1bar) {
        snare.roll(8).vel(0.2 -> 0.9)
    }
}
";
    let sv_res = compile(scoped_vel);
    assert!(sv_res.diagnostics.is_empty(), "{:?}", sv_res.diagnostics);
    let sv_graph = sv_res.graph.expect("sv_graph");
    let intro_snare_vels: Vec<f64> = sv_graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "snare" && e.event_type == EVENT_NOTE_ON && e.time_in_beats < 8.0
        })
        .filter_map(|e| e.params.get("velocity").and_then(|v| v.as_f64()))
        .collect();
    assert!(
        intro_snare_vels.iter().all(|&v| (v - 0.85).abs() < 1e-3),
        "Earlier #intro snare velocities must not be mutated by #drop last(1bar) .vel(): {intro_snare_vels:?}"
    );

    // 3. Length-less `#drop { ... }` extends existing `#drop 4bars { ... }` at [0, 16)
    let ext_sec = r"
bpm: 120
kick = Drum(#kick)
bass = Saw()
#drop 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}
#drop {
    bass [C2 _ C2 _  C2 _ C2 _  C2 _ C2 _  C2 _ C2 _]
}
";
    let ext_res = compile(ext_sec);
    assert!(ext_res.diagnostics.is_empty(), "{:?}", ext_res.diagnostics);
    let ext_graph = ext_res.graph.expect("ext_graph");
    assert_eq!(
        ext_graph.loop_length_beats, 16.0,
        "Extending #drop without a length must reuse 4bars (16 beats), not append 32 beats"
    );
    assert!(
        ext_graph
            .events
            .iter()
            .any(|e| e.target_id == "bass" && e.time_in_beats < 16.0)
    );

    // 4. Two definitions of `#drop` with explicit lengths emit `DuplicateSectionLength`
    let dup_sec = r"
bpm: 120
kick = Drum(#kick)
#drop 4bars { kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _] }
#drop 8bars { kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _] }
";
    let dup_res = compile(dup_sec);
    assert!(
        dup_res
            .diagnostics
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::DuplicateSectionLength)
                && d.severity == SEVERITY_ERROR),
        "Expected DuplicateSectionLength error: {:?}",
        dup_res.diagnostics
    );

    // 5. `bounce_in_place` emits canonical dotless `4bars`, `lead_audio = Audio()`, and `mix { lead mute }`
    let bounced = bounce_in_place(
        "lead = Saw()\n#a 4bars { lead [C4:4bars] }\nsong {\n    #a\n}\n",
        "lead",
        0.0,
        16.0,
        "audio/bounce/lead.wav",
    )
    .expect("bounce_in_place");
    assert!(bounced.contains("lead_audio") && bounced.contains("Audio()"));
    assert!(bounced.contains("dur: 4bars") && !bounced.contains("4.bars"));
    assert!(bounced.contains("mix {") && bounced.contains("mute"));
}

#[test]
fn test_ml56_live_state_machine_file_order_and_non_hardcoded_harmony_and_fft() {
    // 1. LiveStateMachine `then next` uses file declaration order and `self.beats_per_bar`
    let live_script = r"
bpm: 120
meter: 7/8
kick = Drum(#kick)
#intro 4bars { kick [X _ _ _  _ _ _] }
#verse 4bars { kick [X _ _ _  _ _ _] }
#chorus 4bars { kick [X _ _ _  _ _ _] }
live {
    launch: 1bar
    #intro then next
    #verse then next
    #chorus then stop
}
";
    let ast = tonalang::parser::parse_script(live_script).expect("parse live_script");
    let mut evaluator = Evaluator::new();
    evaluator.compile(&ast);
    let mut sm = evaluator.live_state_machine().expect("live_state_machine");
    assert!((sm.launch_quantization_beats() - 3.5).abs() < 1e-6);
    sm.launch_section("intro");
    assert_eq!(
        sm.on_section_iteration_end(),
        LiveTransition::LaunchSection("verse".to_string())
    );
    assert_eq!(
        sm.on_section_iteration_end(),
        LiveTransition::LaunchSection("chorus".to_string())
    );
    assert_eq!(sm.on_section_iteration_end(), LiveTransition::Stop);
    assert_eq!(sm.status, LivePlaybackStatus::Stopped);

    // 2. Non-hardcoded `HarmonicRhythmMismatch` detects mismatch even with arbitrary track names (`synth_a` vs `synth_b`)
    let mismatch_script = r"
bpm: 120
root: F3
scale: #minor
synth_a = PolySynth(waveform: #pad)
synth_b = PolySynth(waveform: #saw)
#main 4bars {
    synth_a [Fm:1bar  Db:1bar  Ab:1bar  Eb:1bar]
    synth_b [F4 Ab4 C5 F5  Db4 F4 Ab4 Db5  Ab3 C4 Eb4 Ab4  Eb4 G4 Bb4 Eb5] * 4
}
";
    let mm_res = compile(mismatch_script);
    assert!(
        mm_res
            .diagnostics
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::HarmonicRhythmMismatch)),
        "Expected HarmonicRhythmMismatch on `synth_a` vs `synth_b` without 'pad'/'arp' in track names, got: {:?}",
        mm_res.diagnostics
    );
    let mm_graph = mm_res.graph.expect("mm_graph");
    let mm_parts = extract_parts(&mm_graph);
    let mm_spans = tonalang::analysis::listening::arrangement::section_spans(&mm_graph, 0, 4);
    let found = find_section_harmonic_rhythm_mismatches(Some(&mm_graph), &mm_parts, &mm_spans);
    assert!(!found.is_empty(), "expected non-empty");

    let report = build_listening_report(&ListeningInputs {
        graph: &mm_graph,
        parts: &mm_parts,
        mix: &silent_track(0, 4),
        rests: &vec![None; mm_parts.len()],
        solos: &[],
    });
    let report_mm: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::HarmonicRhythmMismatch)
        .collect();
    assert_eq!(
        report_mm.len(),
        1,
        "Expected exactly 1 deduplicated HarmonicRhythmMismatch finding in ListeningReport, got: {report_mm:?}"
    );

    // 3. AudioAnalyzer Fft1024 spectral analysis identifies a 1 kHz sine wave centroid accurately
    let sr = 44_100.0_f32;
    let samples: Vec<f32> = (0..44_100)
        .map(|i| (core::f32::consts::TAU * 1000.0 * (i as f32) / sr).sin() * 0.5)
        .collect();
    let analyzer = AudioAnalyzer::new(sr);
    let analysis_report = analyzer.analyze(&samples, &samples, 120.0);
    assert!(
        (analysis_report.spectral_centroid_hz - 1000.0).abs() < 60.0,
        "Expected ~1000 Hz spectral centroid from Fft1024 analysis, got {}",
        analysis_report.spectral_centroid_hz
    );
}
