//! Comprehensive test suite for ML.8:
//! `Tona` Canonical Formatter (`tona_fmt`), Deprecated Syntax Fixer (`tona_fmt_fix`),
//! and Lens Step Matrix Underscore Rest Glyph Conformance (SPEC §18 & Appendix B).

use tonalang::{
    compile,
    formatter::{tona_fmt, tona_fmt_fix},
    lens::{DrumStepState, extract_document_lens, set_drum_step_cell, update_piano_roll_step},
};

const SPEC_EXAMPLE_1: &str = r#"// Night Drive — synthwave, 100 BPM, D minor
bpm: 100
root: D2
scale: #minor
groove: #outrun
kick  = Drum(#kick, punch: 0.8).tape(0.2)
snare = Drum(#snare, tone: 0.4).reverb(mix: 0.25)
hats  = Drum(#hat_closed, decay: 50.ms)
bass  = Saw(cutoff: 300.hz, decay: 180.ms, glide: 30.ms)
pad   = PolySynth(waveform: #pad, voices: 8, attack: 400.ms, release: 1.5.s).chorus(mix: 0.4)
lead  = Pulse(attack: 5.ms, release: 300.ms).lpf(2.khz, res: 0.3).delay(time: 3/16, feedback: 0.4, mix: 0.3).reverb(mix: 0.2)
drums = Bus(kick, snare, hats).compress(ratio: 3, thresh: -14.db)
space = Bus().reverb(room: 0.9)
kick.duck(bass, pad, amount: 0.7, release: 120.ms)

mix {
    drums  -1.db
    bass   -4.db
    pad    -10.db  space: -8.db
    lead   -6.db   space: -14.db  color: #magenta
    space  -6.db
}
#intro 8.bars {
    pad  [Dm9:2.bars  Bbmaj7:2.bars  Gm9:2.bars  A7sus4:2.bars]
    pad.cutoff 600.hz -> 3.khz over 8.bars
}
#verse 16.bars {
    kick  [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hats  [x x x x  x x x x  x x x x  x x x x?]
    bass  [D2 _ D3 _  D2 _ D3 _  Bb1 _ Bb2 _  C2 _ C3 _]
    pad   [Dm9:2.bars  Bbmaj7:2.bars  Gm9:2.bars  A7sus4:2.bars]
}
#chorus 16.bars < #verse {
    lead [A4 ~ ~ ~  F4 ~ G4 ~  A4 ~ C5 ~  A4 ~ ~ _
          G4 ~ ~ ~  E4 ~ F4 ~  G4 ~ A4 ~  E4 ~ ~ _]
    last(1.bar) { snare [x x x x  x x x x  X X X X  X X X X] }
}
#break 8.bars {
    pad  [Gm9:4.bars  A7sus4:4.bars]
    lead [D5:4.bars  E5:4.bars]
}
#outro 8.bars < #intro {
    pad.cutoff 3.khz -> 400.hz over 8.bars
}
song {
    #intro
    #verse
    #chorus x2
    #break
    #chorus  morph: 2.bars
    #outro
    marker 57 "Last chorus"
    loop 25..41
    lead   41  #chorus  dur: 8.bars  fade_out: 1.beat
    hats   49  _
    lead.delay.mix  49: 0.3  57: 0.6  57.3: 0.3 #step
}
live {
    launch: 1.bar
    #intro   then #verse
    #verse   then #chorus
    #chorus  x2 then #break
    #break   then #chorus
    #outro   then stop
}
"#;

const SPEC_EXAMPLE_2: &str = r#"// Dust and Vinyl — boom bap, 88 BPM, F minor
bpm: 88
root: F1
scale: #minor
swing: 0.22
brk   = Sample("breaks/think.wav").slice(16, choke: true).saturate(0.3)
sub   = Sine(decay: 400.ms)
keys  = PolySynth(waveform: #tine_piano, voices: 6).tremolo(rate: 1/8).lofi()
vinyl = Audio().hpf(200.hz)
vox   = Audio(warp: #complex).compress(ratio: 3).reverb(mix: 0.15)
brk.duck(sub, amount: 0.5, release: 60.ms)

mix {
    brk    -3.db
    sub    -6.db
    keys   -9.db   pan: -0.2
    vinyl  -18.db
    vox    -4.db
}
#intro 4.bars {
    vinyl "vinyl_crackle.wav"
    keys  [Fm9:2.bars  Db9:2.bars]
}
#verse 16.bars {
    brk  [0 _ 2 _  4 _ 2 3  0 _ 2 _  4 _ 6.rev 7]
    sub  [1 ~ ~ _  _ _ _ _  b6 ~ ~ _  b7 ~ _ _]
    keys [Fm9:2.bars  Db9:2.bars]
    every(4.bars) { brk [0 _ 2 _  4 _ 2 3  12 13 14 15  12(pitch: +5.semitones) 13 14 15] }
}
#hook 8.bars < #verse {
    vinyl "vinyl_crackle.wav"
    keys.tremolo.depth 0.2 -> 0.6 over 8.bars
}
song {
    #intro
    #verse
    #hook
    #verse
    #hook x2
    vox    5   "verse1_take2.wav"  bpm: 90  fade_in: 20.ms  fade_out: 200.ms
    vox    21  "hook_take5.wav"    loop: 4.bars  dur: 8.bars
    vox    45  "hook_take5.wav"    loop: 4.bars  dur: 16.bars  gain: -1.db
    vinyl  21  _
}
"#;

const SPEC_EXAMPLE_3: &str = r"// Pulse Field — techno, 130 BPM, A minor, with visuals
bpm: 130
root: A1
scale: #minor
kick    = Drum(#kick, punch: 0.9, decay: 300.ms).saturate(0.2)
hats    = Drum(#hat_closed, decay: 40.ms)
acid    = Saw(decay: 200.ms).lpf(800.hz, res: 0.8, type: #diode).distortion(#tube, 0.3)
visuals = VideoOut(theme: #ultraviolet, bloom: 0.5, width: 1920, height: 1080)
kick.duck(acid, amount: 0.6, release: 90.ms)
kick.env(release: 150.ms) * 0.6 -> visuals.bloom

fn rings(p, t) {
    let d = sd_ring(p.kaleido(6), 0.3 + kick.env * 0.25, 0.01 + hats.flux * 0.02)
    glow(d, 0.02, 1.5) * palette(length(p) - t * 0.1) + starfield(p, t) * acid.rms
}
#intro 16.bars {
    kick    [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hats    [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    visuals #minimal_spline
}
#drive 32.bars {
    kick    [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hats    [x x x x  x x x x  x x x x  x x X x]
    acid    [A1 A2 _ A1  C2 _ A1 G2  _ A1 E2 _  A1 _ G1 A2]
    acid.lpf.cutoff 300.hz -> 3.khz over 32.bars
    visuals rings
}
#break 8.bars {
    acid    [A1:4  _ _ _ _  C2:4  _ _ _ _]
    visuals #neon_tunnel
    visuals.speed 0.5 -> 1.5 over 8.bars
}
song {
    #intro
    #drive
    #break
    #drive
    visuals  49  #neon_tunnel  fade_in: 2.beats  transition: #portal
    visuals  57  rings         fade_in: 4.beats
    visuals.zoom  57: 1  89: 2.5
}
";

#[test]
fn test_tona_fmt_idempotence_on_spec_examples_1_to_3() {
    for (idx, example) in [SPEC_EXAMPLE_1, SPEC_EXAMPLE_2, SPEC_EXAMPLE_3]
        .iter()
        .enumerate()
    {
        let once = tona_fmt(example);
        let twice = tona_fmt(&once);
        assert_eq!(
            once,
            twice,
            "tona_fmt on SPEC Example {} must be strictly idempotent:\nDiff:\nleft: {}\nright: {}",
            idx + 1,
            once,
            twice
        );
    }
}

#[test]
fn test_2_space_beat_groups_in_step_patterns() {
    let unformatted_pattern = r"#groove 4.bars {
    kick [X _ _ _ x _ _ _ X _ _ _ x _ x _]
    hats [x x x x x x x x x x x x x x x x]
}
";

    let formatted = tona_fmt(unformatted_pattern);
    assert!(
        formatted.contains("kick [X _ _ _  x _ _ _  X _ _ _  x _ x _]"),
        "Formatted kick pattern should contain 2 spaces between 4-step beat groups:\n{formatted}"
    );
    assert!(
        formatted.contains("hats [x x x x  x x x x  x x x x  x x x x]"),
        "Formatted hats pattern should contain 2 spaces between 4-step beat groups:\n{formatted}"
    );

    // Assert idempotence on beat groups
    let twice = tona_fmt(&formatted);
    assert_eq!(formatted, twice);
}

#[test]
fn test_column_alignment_on_track_assignments_and_block_rows() {
    let unaligned_tracks = r"kick = Drum(#kick)
snare = Drum(#snare)
hat_closed = Drum(#hat_closed)
sub = Sine()
";

    let formatted = tona_fmt(unaligned_tracks);
    assert!(
        formatted.contains("kick       = Drum(#kick)"),
        "Assignments should align =:\n{formatted}"
    );
    assert!(
        formatted.contains("hat_closed = Drum(#hat_closed)"),
        "Assignments should align =:\n{formatted}"
    );

    let unaligned_mix = r"mix {
kick -2.db
snare -4.db space: -12.db
hat_closed -14.db space: -10.db color: #yellow
}
";
    let formatted_mix = tona_fmt(unaligned_mix);
    assert!(
        formatted_mix.contains("kick        -2db"),
        "Mix block track column should be padded:\n{formatted_mix}"
    );
    assert!(
        formatted_mix.contains("hat_closed  -14db   space: -10db  color: #yellow"),
        "Mix block properties should be aligned:\n{formatted_mix}"
    );

    let unaligned_song = r#"song {
#intro
vox 5 "verse1.wav" fade_in: 20.ms
bass 21 #drop dur: 8.bars
vinyl 21 _
}
"#;
    let formatted_song = tona_fmt(unaligned_song);
    assert!(
        formatted_song.contains("vox    5   \"verse1.wav\"  fade_in: 20ms"),
        "Song rows should align track, pos, content, and props:\n{formatted_song}"
    );
    assert!(
        formatted_song.contains("vinyl  21  _"),
        "Song rest row should align track and pos with empty trailing props:\n{formatted_song}"
    );
}

#[test]
fn test_pattern_lenses_emit_underscore_rests_and_2_space_beat_groups() {
    let source = r"bpm: 120
kick = Drum(#kick)
section #groove 4.bars {
    kick.step([x . . . x . . . x . . . x . . .])
}
";

    // Toggle step 1 to Accent
    let res = set_drum_step_cell(source, 0, 1, DrumStepState::Accent, 1.0)
        .expect("set_drum_step_cell should succeed");

    assert!(
        res.new_source
            .contains("[x X _ _  x _ _ _  x _ _ _  x _ _ _]"),
        "Drum lens must emit _ for rests and 2 spaces between 4-step groups:\n{}",
        res.new_source
    );
    assert!(
        !res.new_source.contains(" .") && !res.new_source.contains(". "),
        "Must not contain dot rests: {}",
        res.new_source
    );

    // Melodic sequence with piano roll lens
    let melodic_source = r"bpm: 120
root: C3
scale: #minor
lead = PolySynth()
section #verse 4.bars {
    lead [C3 . . . Eb3 . . . G3 . . . Bb3 . . .]
}
";

    let mel_lens = extract_document_lens(melodic_source);
    assert_eq!(mel_lens.melodic_sequences.len(), 1);

    // Update step 2 to D3
    let edit_mel =
        update_piano_roll_step(melodic_source, 0, 2, vec!["D3".to_string()], 0.8, 1.0, 1.0)
            .expect("update_piano_roll_step should succeed");

    assert!(
        edit_mel
            .new_source
            .contains("[C3 _ D3 _  Eb3 _ _ _  G3 _ _ _  Bb3 _ _ _]"),
        "Piano roll lens must emit _ for rests and 2 spaces between beat groups:\n{}",
        edit_mel.new_source
    );
}

#[test]
fn test_tona_fmt_fix_upgrades_legacy_code() {
    let legacy_script = r"tempo: 128
key: D1
let kick = Drum(#kick) > tape(0.2) > out
let snare = Drum(#snare) > reverb(mix: 0.15) > out
synth acid: Saw(decay: 200.ms)
let bus = Bus(kick, snare)

section #drop(4.bars) {
    kick.step([x . . .  x . . .  x . . .  x . . .])
    snare.play([. . . .  X . . .  . . . .  X . . .])
    acid.cutoff 300.hz ~> 1.8.khz in 4.bars
}

arrangement {
    #drop
}

perform {
    #drop then stop
}
";

    // Under single-dialect SPEC.md, unmigrated Appendix B syntax is rejected with RemovedSpelling errors
    let legacy_compile = compile(legacy_script);
    let had_removed_errors = legacy_compile.diagnostics.iter().any(|d| {
        d.severity == "error"
            && (d.message.contains("RemovedSpelling")
                || d.message.contains("arrangement")
                || d.message.contains("perform")
                || d.message.contains("tempo"))
    });
    assert!(
        had_removed_errors,
        "Legacy code must trigger RemovedSpelling compile errors: {:?}",
        legacy_compile.diagnostics
    );

    // Upgrade via tona_fmt_fix
    let upgraded = tona_fmt_fix(legacy_script);

    assert!(
        upgraded.contains("bpm: 128"),
        "tempo: should be upgraded to bpm:\n{upgraded}"
    );
    assert!(
        upgraded.contains("root: D1"),
        "key: should be upgraded to root:\n{upgraded}"
    );
    assert!(
        upgraded.contains("kick  = Drum(#kick).tape(0.2)"),
        "let and pipe syntax should be upgraded:\n{upgraded}"
    );
    assert!(
        upgraded.contains("snare = Drum(#snare).reverb(mix: 0.15)"),
        "pipe syntax should be upgraded:\n{upgraded}"
    );
    assert!(
        upgraded.contains("acid  = Saw(decay: 200ms)"),
        "synth prefix should be upgraded:\n{upgraded}"
    );
    assert!(
        !upgraded.contains("> out"),
        "> out should be dropped:\n{upgraded}"
    );
    assert!(
        upgraded.contains("kick  [x _ _ _  x _ _ _  x _ _ _  x _ _ _]"),
        ".step([...]) should be upgraded to bare [...] with _ rests and 2-space groups:\n{upgraded}"
    );
    assert!(
        upgraded.contains("snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]"),
        ".play([...]) should be upgraded to bare [...] with _ rests and 2-space groups:\n{upgraded}"
    );
    assert!(
        upgraded.contains("acid.cutoff 300hz -> 1.8khz over 4bars"),
        "~> and in 4.bars should be upgraded to -> and over 4bars:\n{upgraded}"
    );
    assert!(
        upgraded.contains("song {"),
        "arrangement {{ }} should be upgraded to song {{ }}:\n{upgraded}"
    );
    assert!(
        upgraded.contains("live {"),
        "perform {{ }} should be upgraded to live {{ }}:\n{upgraded}"
    );

    // Compile upgraded source: must compile cleanly with ZERO diagnostics and schedule all events
    let upgraded_compile = compile(&upgraded);
    assert!(
        upgraded_compile.diagnostics.is_empty(),
        "Upgraded code must compile with ZERO diagnostics, got: {:?}",
        upgraded_compile.diagnostics
    );

    let upgraded_event_count = upgraded_compile
        .graph
        .as_ref()
        .map_or(0, |g| g.events.len());
    assert!(
        upgraded_event_count >= 24,
        "Upgraded 4-bar #drop section must schedule kick, snare, and cutoff ramp events, got {upgraded_event_count}"
    );

    // Assert idempotence on the upgraded code
    let fixed_twice = tona_fmt(&upgraded);
    assert_eq!(upgraded, fixed_twice);
}

#[test]
fn test_tona_fmt_singular_units_default_pruning_and_legacy_arrow_ctor_fixes() {
    let legacy = r"bpm: 120
let drums = DrumMachine { pan: 0.0, type: #kick, gain: 0db }
let pad = PolySynth(voices: 6, keyboard_pan: 0.0, gain: 0.52)
macro energy = 0.5 -> {
    drums.decay: 50ms..200ms
}

#groove 11bars {
    pad [C4:1bar] * 11
    last(1bars) {
        drums ([x x x x].map_velocity(v -> v * 0.8))
    }
    drums.decay 50ms -> 200ms over 1bars curve: #smooth
}
";

    let upgraded = tona_fmt_fix(legacy);
    assert!(
        upgraded.contains("drums = Drum(type: #kick)"),
        "DrumMachine curly config and default pan: 0.0 / gain: 0db should be upgraded and pruned:\n{upgraded}"
    );
    assert!(
        upgraded.contains("keyboard_pan: 0, gain: 0.52"),
        "keyboard_pan must survive pan: 0.0 pruning (written `0`, SPEC §18.5 no trailing zeros):\n{upgraded}"
    );
    assert!(
        upgraded.contains("macro energy = 0.5 {"),
        "Legacy macro header '-> {{' should be stripped:\n{upgraded}"
    );
    assert!(
        upgraded.contains("#groove 11bars {"),
        "11bars must not be corrupted by singular unit normalization:\n{upgraded}"
    );
    assert!(
        upgraded.contains("last(1bar)"),
        "1bars must be normalized to singular 1bar:\n{upgraded}"
    );
    assert!(
        upgraded.contains(".map_velocity(v => v * 0.8)"),
        "Legacy '->' lambda inside .map_velocity should be upgraded to '=>':\n{upgraded}"
    );
    assert!(
        upgraded.contains("drums.decay 50ms -> 200ms over 1bar") && !upgraded.contains("#smooth"),
        "Default curve: #smooth and 1bars should be normalized on ramps:\n{upgraded}"
    );

    let compiled = compile(&upgraded);
    assert!(
        compiled.diagnostics.is_empty(),
        "Upgraded code must compile with ZERO diagnostics, got: {:?}",
        compiled.diagnostics
    );

    let re_formatted = tona_fmt(&upgraded);
    assert_eq!(upgraded, re_formatted);
}

#[test]
fn test_tona_fmt_fix_appendix_b_patterns_units_sections_and_ramps() {
    let legacy = r#"import "tracks/bass.tona"
bpm: 128
kit #punchy_dance
brk = Sampler("breaks/think.wav").chop(16)
mic = Mic()
vox = AudioIn()

section "Main Groove" (bars: 8) {
    brk [0@8 _ ~6 12^+5  0:1st _ 2 3:fill]
    pickup(1.bt) { brk [x x x x] }
    brk.cutoff 400.hz -> 3.khz over 2.sec curve: #exp
}
"#;

    let upgraded = tona_fmt_fix(legacy);
    assert!(
        upgraded.contains("use \"tracks/bass.tona\""),
        "import should be upgraded to use:\n{upgraded}"
    );
    assert!(
        upgraded.contains("kit: #punchy_dance"),
        "kit #punchy_dance should be upgraded to kit: #punchy_dance:\n{upgraded}"
    );
    assert!(
        upgraded.contains("brk = Sample(\"breaks/think.wav\").slice(16)"),
        "Sampler and .chop(16) should be upgraded to Sample and .slice(16):\n{upgraded}"
    );
    assert!(
        upgraded.contains("mic = Audio(in: 1)") && upgraded.contains("vox = Audio(in: 1)"),
        "Mic() and AudioIn() should be upgraded to Audio(in: 1):\n{upgraded}"
    );
    assert!(
        upgraded.contains("#main_groove 8bars {"),
        "section \"Main Groove\" (bars: 8) should be upgraded to #main_groove 8bars:\n{upgraded}"
    );
    assert!(
        upgraded.contains("brk [0@0.8 _ 6.rev 12(pitch: +5semitones)  0?1st _ 2 3?fill]"),
        "Pattern tokens (@8, ~6, 12^+5, :1st, :fill) should be upgraded:\n{upgraded}"
    );
    assert!(
        upgraded.contains("last(1beat)"),
        "pickup(1.bt) should be upgraded to last(1beat):\n{upgraded}"
    );
    assert!(
        upgraded.contains("brk.cutoff 400hz -> 3khz over 2s #exp"),
        "2.sec and curve: #exp should be upgraded to 2s #exp:\n{upgraded}"
    );

    let re_formatted = tona_fmt(&upgraded);
    assert_eq!(upgraded, re_formatted);
}

#[test]
fn test_multi_bar_pattern_lines_put_one_bar_per_line_with_leading_bar_lines() {
    // SPEC §18.3: a pattern longer than one bar is written one bar per line, and every
    // continuation line starts with `|` aligned under the first step. Hand-written lines that
    // hold two bars each must be split so that EVERY continuation line (including the ones that
    // began a new source line) carries the bar line.
    let two_bars_per_line = "bpm: 120\nsnare = Drum(#snare)\n\n#build 4bars {\n    \
        snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _  x _ x _  x _ x _  x _ x _  x _ x _\n           \
        x x x x  x x x x  X X X X  X X X X  [X X] [X X] [X X] [X X]  [X X] [X X] [X X] [X X]  _ _ _ _  _ _ _ _]\n}\n";
    let expected_pattern = "    snare [ _ _ _ _  X _ _ _  _ _ _ _  X _ _ _\n          \
        | x _ x _  x _ x _  x _ x _  x _ x _\n          \
        | x x x x  x x x x  X X X X  X X X X\n          \
        | [X X] [X X] [X X] [X X]  [X X] [X X] [X X] [X X]  _ _ _ _  _ _ _ _ ]\n";

    let formatted = tona_fmt(two_bars_per_line);
    assert!(
        formatted.contains(expected_pattern),
        "Every bar after the first must start its own `|` line:\n{formatted}"
    );
    assert_eq!(
        tona_fmt(&formatted),
        formatted,
        "Bar-per-line layout must be idempotent"
    );
    let compiled = compile(&formatted);
    assert!(
        compiled.diagnostics.is_empty(),
        "Bar lines must land on bar boundaries (no BarLineMisplaced): {:?}",
        compiled.diagnostics
    );

    // Steps with an explicit length make the bar position unknown, so no bar line is inserted.
    let lengths = "bpm: 120\npad = Saw()\n\n#intro 8bars {\n    pad [Fm9:2bars  Db:2bars\n         Ab:2bars  Eb:2bars]\n}\n";
    let formatted_lengths = tona_fmt(lengths);
    assert!(
        !formatted_lengths.contains('|'),
        "Lines of explicit-length steps must not gain bar lines:\n{formatted_lengths}"
    );
}
