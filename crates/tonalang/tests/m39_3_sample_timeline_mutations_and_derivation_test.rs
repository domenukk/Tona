//! M39.3 Integration Tests: `Audio()` track spawning, `(track, beat)` & multi-stem audio clip
//! placement, canonical `song { }` audio property mutations (`pitch:`, `reverse`, `warp:`,
//! `bpm:`, `loop: <dur>`), and real `MipmapWaveformPyramid` zoom-LOD signed stereo derivation.

use std::collections::BTreeMap;

use tonalang::{
    ffi_clip_derivation::{
        CompactClipWaveformPyramid, derive_arrangement_slice_with_sample_lookup,
        extract_clips_from_source_for_track, extract_clips_from_source_for_track_with_samples,
    },
    lens::{
        arrangement_and_fx::spawn_instrument_in_script,
        extract_document_lens,
        workspace::{
            AudioStemPlacement, SongClipMutation, apply_song_clip_mutation_to_source,
            place_audio_clip_on_timeline_in_source, place_multi_stem_audio_clips_in_source,
        },
    },
    parse_script,
    runtime::SampleBuffer,
};

fn build_asymmetric_stereo_sample(frames: usize, sample_rate: f32) -> SampleBuffer {
    let mut data = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let phase = (i as f32) / (frames.max(1) as f32);
        // Asymmetric stereo: L mostly positive ramp up to +0.9, R negative burst down to -0.75
        let l = (0.15 + 0.75 * phase).clamp(-1.0, 1.0);
        let r = (-0.10 - 0.65 * (1.0 - phase)).clamp(-1.0, 1.0);
        data.push(l);
        data.push(r);
    }
    SampleBuffer {
        data,
        sample_rate,
        channels: 2,
        slices: Vec::new(),
    }
}

#[test]
fn spawn_audio_track_emits_canonical_audio_decl_without_sampler_or_melodic_pattern() {
    let src = "bpm: 124\nlead = PolySynth()\nmix {\n    lead 0db\n}\n#main 4bars {\n    lead [C4 _ E4 _]\n}\n";
    let res = spawn_instrument_in_script(src, "New Audio", "Audio")
        .expect("spawn_instrument_in_script must succeed for Audio");
    assert!(
        res.new_source.contains("new_audio = Audio()"),
        "Expected canonical Audio() declaration, got:\n{}",
        res.new_source
    );
    assert!(
        !res.new_source.contains("Sample("),
        "Must never emit Sample(...) for Audio track:\n{}",
        res.new_source
    );
    assert!(
        !res.new_source.contains("new_audio [C3"),
        "Must never emit synthetic melodic notes for Audio track:\n{}",
        res.new_source
    );
    let parsed = parse_script(&res.new_source);
    assert!(
        parsed.is_ok(),
        "Spawned Audio() script must parse cleanly: {:?}",
        parsed.err()
    );
}

#[test]
fn place_audio_clip_reuses_audio_track_or_creates_canonical_audio_tracks_at_exact_beat() {
    let base = "bpm: 120\nlead = PolySynth()\nvox = Audio()\nmix {\n    lead 0db\n    vox 0db\n}\n#main 4bars {\n    lead [C4 _ E4 _]\n}\n";

    // 1. Dropping onto existing Audio() track at beat 9.0 (bar 3, beat 2 -> 3.2) reuses `vox`.
    let (with_vox_clip, tid1) = place_audio_clip_on_timeline_in_source(
        base,
        Some("vox"),
        9.0,
        "audio/take1.wav",
        Some(8.0),
        Some(120.0),
    )
    .expect("place on existing Audio() track must succeed");
    assert_eq!(tid1, "vox");
    assert!(
        with_vox_clip.contains("vox  3.2  \"audio/take1.wav\""),
        "Expected exact bar.beat 3.2 placement on vox:\n{with_vox_clip}"
    );
    assert!(
        parse_script(&with_vox_clip).is_ok(),
        "Script after placement must parse cleanly:\n{with_vox_clip}"
    );

    // 2. Dropping onto non-audio track (`lead`) creates a new canonical Audio() track for the file.
    let (with_riser, tid2) = place_audio_clip_on_timeline_in_source(
        &with_vox_clip,
        Some("lead"),
        16.0,
        "fx/riser.wav",
        Some(4.0),
        None,
    )
    .expect("place onto non-audio track must create Audio() track");
    assert_eq!(tid2, "riser");
    assert!(
        with_riser.contains("riser = Audio()"),
        "Expected new riser = Audio() track:\n{with_riser}"
    );
    assert!(
        with_riser.lines().any(|l| l.split_whitespace().take(3).eq([
            "riser",
            "5",
            "\"fx/riser.wav\""
        ])),
        "Expected bar 5 placement on riser:\n{with_riser}"
    );
    assert!(parse_script(&with_riser).is_ok());

    // 3. Multi-stem drop creates separate Audio() tracks at exact drop beat.
    let stems = vec![
        AudioStemPlacement {
            sample_path: String::from("stems/drums_stem.wav"),
            dur_beats: Some(16.0),
            clip_bpm: Some(128.0),
            target_track: Some(String::from("vox")),
        },
        AudioStemPlacement {
            sample_path: String::from("stems/bass_stem.wav"),
            dur_beats: Some(16.0),
            clip_bpm: Some(128.0),
            target_track: Some(String::from("vox")),
        },
    ];
    let (multi_src, multi_tids) = place_multi_stem_audio_clips_in_source(base, &stems, 4.0)
        .expect("multi-stem placement must succeed");
    assert_eq!(
        multi_tids,
        vec![String::from("drums_stem"), String::from("bass_stem")]
    );
    assert!(
        multi_src
            .lines()
            .any(|l| l.split_whitespace().eq(["drums_stem", "=", "Audio()"]))
    );
    assert!(
        multi_src
            .lines()
            .any(|l| l.split_whitespace().eq(["bass_stem", "=", "Audio()"]))
    );
    assert!(multi_src.lines().any(|l| {
        l.split_whitespace()
            .take(3)
            .eq(["drums_stem", "2", "\"stems/drums_stem.wav\""])
    }));
    assert!(multi_src.lines().any(|l| {
        l.split_whitespace()
            .take(3)
            .eq(["bass_stem", "2", "\"stems/bass_stem.wav\""])
    }));
    assert!(parse_script(&multi_src).is_ok());
}

#[test]
fn update_audio_properties_mutates_pitch_reverse_warp_bpm_and_preserves_explicit_loop_dur() {
    let initial = "bpm: 120\nvox = Audio()\nsong {\n    vox 1 \"audio/take1.wav\" dur: 4bars loop: 2bars\n}\n";
    let lens = extract_document_lens(initial);

    // 1. Mutate warp (#complex_pro), bpm (92), pitch (+3semitones), reverse (true), preserving loop: 2bars
    let (step1, _) = apply_song_clip_mutation_to_source(
        initial,
        "vox",
        "take1.wav",
        &SongClipMutation::UpdateAudioProperties {
            gain_db: Some(-2.5),
            fade_in_beats: Some(1.0),
            fade_out_beats: Some(2.0),
            fade_curve: Some(String::from("smooth")),
            loop_enabled: Some(true),
            loop_length_beats: None,
            warp_mode: Some(String::from("#complex_pro")),
            source_bpm: Some(92.0),
            pitch_semitones: Some(3.0),
            reverse: Some(true),
            start_beat: Some(0.0),
            clip_label: Some(String::from("audio/take1.wav")),
        },
        &lens,
    )
    .expect("UpdateAudioProperties step 1 must succeed");

    assert!(
        step1.contains("warp: #complex_pro"),
        "Missing warp:\n{step1}"
    );
    assert!(step1.contains("bpm: 92"), "Missing bpm:\n{step1}");
    assert!(
        step1.contains("pitch: +3semitones"),
        "Missing pitch:\n{step1}"
    );
    assert!(step1.contains("reverse"), "Missing reverse:\n{step1}");
    assert!(
        step1.contains("loop: 2bars"),
        "Enabling loop must preserve explicit loop: 2bars:\n{step1}"
    );
    assert!(
        parse_script(&step1).is_ok(),
        "Mutated step1 must parse cleanly:\n{step1}"
    );

    // 2. Resize loop to 6 beats -> loop: 6beats, switch warp to #off, pitch to -4semitones, reverse off
    let lens1 = extract_document_lens(&step1);
    let (step2, _) = apply_song_clip_mutation_to_source(
        &step1,
        "vox",
        "take1.wav",
        &SongClipMutation::UpdateAudioProperties {
            gain_db: None,
            fade_in_beats: None,
            fade_out_beats: None,
            fade_curve: None,
            loop_enabled: Some(true),
            loop_length_beats: Some(6.0),
            warp_mode: Some(String::from("#off")),
            source_bpm: None,
            pitch_semitones: Some(-4.0),
            reverse: Some(false),
            start_beat: Some(0.0),
            clip_label: Some(String::from("audio/take1.wav")),
        },
        &lens1,
    )
    .expect("UpdateAudioProperties step 2 must succeed");

    assert!(
        step2.contains("loop: 6beats"),
        "Expected loop: 6beats:\n{step2}"
    );
    assert!(
        step2.contains("warp: #off"),
        "Expected warp: #off:\n{step2}"
    );
    assert!(
        step2.contains("pitch: -4semitones"),
        "Expected pitch: -4semitones:\n{step2}"
    );
    assert!(
        !step2.split_whitespace().any(|t| t == "reverse"),
        "Reverse must be cleanly removed:\n{step2}"
    );
    assert!(
        parse_script(&step2).is_ok(),
        "Mutated step2 must parse cleanly:\n{step2}"
    );

    // 3. Disable loop & reset pitch to 0 -> cleanly removes loop: 6beats (no `: 6beats` debris!) and pitch:
    let lens2 = extract_document_lens(&step2);
    let (step3, _) = apply_song_clip_mutation_to_source(
        &step2,
        "vox",
        "take1.wav",
        &SongClipMutation::UpdateAudioProperties {
            gain_db: None,
            fade_in_beats: None,
            fade_out_beats: None,
            fade_curve: None,
            loop_enabled: Some(false),
            loop_length_beats: None,
            warp_mode: Some(String::from("#complex")),
            source_bpm: None,
            pitch_semitones: Some(0.0),
            reverse: None,
            start_beat: Some(0.0),
            clip_label: Some(String::from("audio/take1.wav")),
        },
        &lens2,
    )
    .expect("UpdateAudioProperties step 3 must succeed");

    assert!(
        !step3.contains("loop:") && !step3.contains(": 6beats"),
        "Disabling loop must leave zero dangling colon/duration debris:\n{step3}"
    );
    assert!(
        !step3.contains("pitch:"),
        "Pitch 0 must omit pitch: property:\n{step3}"
    );
    assert!(step3.contains("warp: #complex"));
    assert!(
        parse_script(&step3).is_ok(),
        "Mutated step3 must parse cleanly:\n{step3}"
    );
}

#[test]
fn derive_audio_clips_exposes_real_mipmap_pyramid_lod_and_individual_wav_filenames() {
    let source = concat!(
        "bpm: 120\n",
        "vox = Audio()\n",
        "song {\n",
        "    vox 1 \"audio/take1.wav\" from: 2beats dur: 4bars gain: -3db fade_in: 1beat #smooth fade_out: 2beats #exp warp: #complex_pro bpm: 118 pitch: +2semitones reverse\n",
        "    vox 5 \"fx/riser.wav\" dur: 2bars loop: 1bar\n",
        "}\n",
    );
    let ast = parse_script(source).expect("Audio clip song must parse cleanly");
    let lens = extract_document_lens(source);

    let mut bank: BTreeMap<String, SampleBuffer> = BTreeMap::new();
    // 16_384 frames => detail_16 has 1024 buckets, mid_256 has 64 buckets, overview_4096 has 4 buckets
    bank.insert(
        String::from("audio/take1.wav"),
        build_asymmetric_stereo_sample(16_384, 44_100.0),
    );

    let slice = derive_arrangement_slice_with_sample_lookup(source, &ast, |k| bank.get(k));
    assert_eq!(slice.clips.len(), 2);

    let take1 = &slice.clips[0];
    assert_eq!(take1.sample_path.as_deref(), Some("audio/take1.wav"));
    assert_eq!(take1.sample_display_name.as_deref(), Some("take1.wav"));
    assert_eq!(take1.label, "take1.wav");
    assert!((take1.slip_offset_beats - 2.0).abs() < 1e-6);
    assert!((take1.gain_db - (-3.0)).abs() < 1e-6);
    assert!((take1.fade_in_beats - 1.0).abs() < 1e-6);
    assert_eq!(take1.fade_in_curve.as_deref(), Some("#smooth"));
    assert!((take1.fade_out_beats - 2.0).abs() < 1e-6);
    assert_eq!(take1.fade_out_curve.as_deref(), Some("#exp"));
    assert_eq!(take1.warp.as_deref(), Some("#complex_pro"));
    assert_eq!(take1.bpm, Some(118.0));
    assert_eq!(take1.pitch_semitones, Some(2.0));
    assert!(take1.reverse);
    assert!(
        !take1.loop_enabled,
        "One-shot audio clip without loop: must have loop_enabled=false"
    );

    let pyramid: &CompactClipWaveformPyramid = take1
        .waveform_pyramid
        .as_ref()
        .expect("take1.wav must carry real CompactClipWaveformPyramid");
    assert_eq!(pyramid.channels, 2);
    assert_eq!(pyramid.total_frames, 16_384);
    assert_eq!(pyramid.detail_16.len(), 1024);
    assert_eq!(pyramid.mid_256.len(), 64);
    assert_eq!(pyramid.overview_4096.len(), 4);
    assert_eq!(pyramid.select_level_for_zoom(32.0).len(), 1024);
    assert_eq!(pyramid.select_level_for_zoom(512.0).len(), 64);
    assert_eq!(pyramid.select_level_for_zoom(8192.0).len(), 4);
    // Verify signed stereo asymmetry (L positive, R negative)
    assert!(pyramid.overview_4096[0].max_l > 0.1);
    assert!(pyramid.overview_4096[0].min_r < -0.5);

    let riser = &slice.clips[1];
    assert_eq!(riser.sample_display_name.as_deref(), Some("riser.wav"));
    assert_eq!(riser.label, "riser.wav");
    assert!(
        riser.loop_enabled,
        "Clip with loop: 1bar must have loop_enabled=true"
    );
    assert!((riser.loop_length_bars - 1.0).abs() < 1e-6);
    assert!(
        riser.waveform_pyramid.is_none(),
        "Unloaded sample must honestly have waveform_pyramid=None"
    );

    // Also verify StudioArrangementClipState derivation:
    let unloaded = extract_clips_from_source_for_track("vox", source, &lens, None);
    assert_eq!(unloaded.len(), 2);
    assert_eq!(unloaded[0].label, "take1.wav");
    assert_eq!(unloaded[1].label, "riser.wav");
    assert!(!unloaded[0].is_midi);
    assert!(
        unloaded[0].waveform_peaks.is_empty(),
        "Unloaded audio clip must not invent synthetic 8-bin stub peaks"
    );

    let maybe_sb = ast.body.iter().find_map(|s| match s {
        tonalang::types::ast::Statement::Song(sb) => Some(sb),
        _ => None,
    });
    let with_pcm = extract_clips_from_source_for_track_with_samples(
        "vox",
        source,
        &lens,
        None,
        maybe_sb,
        |k| bank.get(k),
    );
    assert_eq!(with_pcm[0].waveform_peaks.len(), 64);
    assert!(
        with_pcm[0].waveform_peaks.iter().any(|&p| p > 0.7),
        "Loaded PCM clip must expose real non-stub peak amplitudes"
    );
}
