use super::*;

#[test]
fn test_stereo_slice_audition_frame_bounds_and_lr_channels() {
    let mut engine = WasmAudioRuntime::new(48_000.0);
    let frames = 400usize;
    let mut interleaved = Vec::with_capacity(frames * 2);
    for frame_idx in 0..frames {
        if frame_idx < 200 {
            interleaved.push(0.5_f32);
            interleaved.push(-0.25_f32);
        } else {
            interleaved.push(0.8_f32);
            interleaved.push(-0.6_f32);
        }
    }
    engine.register_sample_pcm("stereo_chop.wav", &interleaved, 48_000.0, 2);

    let enqueued = engine.enqueue_slice_audition_voice(SliceAuditionParams {
        sample_name: "stereo_chop.wav",
        slice_index: 1,
        slice_count: 2,
        start_ratio: 0.0,
        end_ratio: 1.0,
        pitch_semitones: 0.0,
        velocity: 1.0,
        repeat_count: 1,
        is_reversed: false,
    });
    assert!(enqueued, "Expected stereo slice voice to be enqueued");
    assert_eq!(engine.active_slice_voices.len(), 1);
    assert_eq!(
        engine.active_slice_voices[0].slice_start, 200,
        "Stereo slice 1 of 2 over 400 frames must start at frame 200"
    );
    assert_eq!(
        engine.active_slice_voices[0].sub_len, 200,
        "Stereo slice 1 of 2 over 400 frames must have sub_len 200 frames"
    );

    let mut left = vec![0.0_f32; 16];
    let mut right = vec![0.0_f32; 16];
    engine.mix_active_slice_voices(&mut left, &mut right);

    for i in 0..16 {
        assert!(
            (left[i] - 0.8).abs() < 1e-5,
            "Expected left[{i}] == 0.8, got {}",
            left[i]
        );
        assert!(
            (right[i] - (-0.6)).abs() < 1e-5,
            "Expected right[{i}] == -0.6, got {}",
            right[i]
        );
    }
}

#[test]
fn m40_1_distinct_basename_aliases_share_one_arc_and_render_as_multiclip_and_slice() {
    let peak_abs = |buf: &[f32]| buf.iter().copied().fold(0.0_f32, |a, s| a.max(s.abs()));
    let sr = 48_000.0_f32;
    let pcm_intro: Vec<f32> = (0..12_000)
        .flat_map(|i| {
            let s = (core::f32::consts::TAU * 220.0 * (i as f32) / sr).sin() * 0.45;
            [s, s]
        })
        .collect();
    let pcm_hook: Vec<f32> = (0..12_000)
        .flat_map(|i| {
            let s = (core::f32::consts::TAU * 660.0 * (i as f32) / sr).sin() * 0.7;
            [s, s]
        })
        .collect();

    // 1. Register distinct-basename aliases (grouped + separate `is_new_content == false` call)
    let mut rt = WasmAudioRuntime::new(sr);
    rt.register_sample_pcm_with_aliases("audio/intro_pad.wav", "", &pcm_intro, sr, 2);
    rt.register_sample_pcm_with_aliases(
        "audio/hook_alpha.wav",
        "audio/chorus_bravo.wav\n@samples/hook_alpha.wav",
        &pcm_hook,
        sr,
        2,
    );
    rt.register_sample_pcm_with_aliases("stems/outro_charlie.wav", "", &pcm_hook, sr, 2);

    assert_eq!(rt.registered_sample_unique_buffer_count(), 2);
    assert_eq!(rt.runtime.sample_bank.len(), 2);
    assert!(rt.sample_aliases_share_buffer("audio/hook_alpha.wav", "audio/chorus_bravo.wav"));
    assert!(rt.sample_aliases_share_buffer("audio/hook_alpha.wav", "stems/outro_charlie.wav"));
    assert!(rt.sample_aliases_share_buffer("hook_alpha.wav", "@samples/hook_alpha.wav"));

    // 2. Audition both distinct-basename aliases via `play_sample_slice` (no Sampler node)
    let slice_params = [1.0_f32, 4.0, 0.0, 1.0, 0.2, 0.0, 8_000.0, 1.0, 0.9, 1.0];
    for alias in ["audio/chorus_bravo.wav", "stems/outro_charlie.wav"] {
        rt.set_playing(false);
        assert!(rt.play_sample_slice(alias, &slice_params, false, "lowpass"));
        let out = rt.render_interleaved_block(1_024);
        assert!(
            peak_abs(&out) > 0.2,
            "play_sample_slice({alias}) must play shared Arc<Vec<f32>>, got {}",
            peak_abs(&out)
        );
    }

    // 3. Multi-clip `Audio()` track: non-overlapping bars 1, 2, 3 -> clip #2 & #3 are shared aliases!
    let mut rt_clips = WasmAudioRuntime::new(sr);
    rt_clips.register_sample_pcm_with_aliases("audio/intro_pad.wav", "", &pcm_intro, sr, 2);
    rt_clips.register_sample_pcm_with_aliases(
        "audio/hook_alpha.wav",
        "audio/chorus_bravo.wav",
        &pcm_hook,
        sr,
        2,
    );
    rt_clips.register_sample_pcm_with_aliases("stems/outro_charlie.wav", "", &pcm_hook, sr, 2);
    assert_eq!(rt_clips.runtime.sample_bank.len(), 2);

    let script = "bpm: 240\nautomix: off\nvox = Audio(warp: #off)\nsong {\n    vox 1 \"audio/intro_pad.wav\" dur: 1bar\n    vox 2 \"audio/chorus_bravo.wav\" dur: 1bar\n    vox 3 \"stems/outro_charlie.wav\" dur: 1bar\n}\n";
    assert!(
        rt_clips
            .load_script(script)
            .expect("load multiclip script")
            .contains("\"ok\":true")
    );
    rt_clips.set_playing(true);
    // At 240 BPM & 48 kHz, 1 bar (4 beats) == 48,000 stereo frames; each sample lasts 12,000 frames.
    let clip1 = rt_clips.render_interleaved_block(48_000);
    let clip2 = rt_clips.render_interleaved_block(48_000);
    let clip3 = rt_clips.render_interleaved_block(48_000);
    let (p1, p2, p3) = (peak_abs(&clip1), peak_abs(&clip2), peak_abs(&clip3));
    assert!(p1 > 0.2, "clip #1 silent: {p1}");
    assert!(p2 > 0.3, "clip #2 (chorus_bravo alias) silent: {p2}");
    assert!(
        p3 > 0.3,
        "clip #3 (outro_charlie is_new_content=false alias) silent: {p3}"
    );
    assert!(
        (p2 - p3).abs() < 1e-2,
        "clip #2 and clip #3 share identical PCM so peaks must match: p2={p2}, p3={p3}"
    );

    // 4. Verify `play_sample_slice` plays BOTH a declared sampler node AND an unattached alias!
    let sampler_script =
        "bpm: 120\nautomix: off\nchop = Audio(\"stems/outro_charlie.wav\")\nchop > out\n";
    rt_clips
        .load_script(sampler_script)
        .expect("load sampler script");
    for alias in ["stems/outro_charlie.wav", "audio/chorus_bravo.wav"] {
        rt_clips.set_playing(false);
        assert!(rt_clips.play_sample_slice(alias, &slice_params, false, "lowpass"));
        assert!(
            peak_abs(&rt_clips.render_interleaved_block(2_048)) > 0.05,
            "play_sample_slice({alias}) with active graph must render audible audio"
        );
    }

    // 5. Reverse order: load_script FIRST, then register shared aliases -> clip #2 & #3 still audible!
    let mut rt_late = WasmAudioRuntime::new(sr);
    rt_late.set_playing(false);
    rt_late
        .load_script(script)
        .expect("load script before samples");
    rt_late.register_sample_pcm_with_aliases("audio/intro_pad.wav", "", &pcm_intro, sr, 2);
    rt_late.register_sample_pcm_with_aliases(
        "audio/hook_alpha.wav",
        "audio/chorus_bravo.wav",
        &pcm_hook,
        sr,
        2,
    );
    rt_late.register_sample_pcm_with_aliases("stems/outro_charlie.wav", "", &pcm_hook, sr, 2);
    assert_eq!(rt_late.runtime.sample_bank.len(), 2);
    rt_late.set_playing(true);
    let late_c1 = rt_late.render_interleaved_block(48_000);
    let late_c2 = rt_late.render_interleaved_block(48_000);
    let late_c3 = rt_late.render_interleaved_block(48_000);
    assert!(peak_abs(&late_c1) > 0.05, "post-load clip #1 silent");
    assert!(peak_abs(&late_c2) > 0.05, "post-load clip #2 alias silent");
    assert!(peak_abs(&late_c3) > 0.05, "post-load clip #3 alias silent");
}
