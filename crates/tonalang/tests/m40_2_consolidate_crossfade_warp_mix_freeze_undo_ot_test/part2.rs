use super::*;

#[test]
fn m40_2_3_zero_alloc_rt_warp_cepstral_complex_pro_and_piecewise_warp_markers() {
    // 3A. Zero heap allocs & zero deallocs in RT `SamplerNode::process_buffer` for `#beats`/`#complex`/`#complex_pro`
    let vowel = synthesize_formant_vowel(150.0, SR as usize);
    let vowel_buf = SampleBuffer {
        data: vowel.clone(),
        sample_rate: SR as f32,
        channels: 1,
        slices: Vec::new(),
    };
    for (warp_tag, stretch_param) in [
        ("#beats", 0.67_f32),
        ("#complex", 0.90),
        ("#complex_pro", 1.0),
    ] {
        let src = format!(
            r#"bpm: 120
vox = Audio(warp: {warp_tag})
song {{
    vox 1 "vowel.wav" dur: 2beats bpm: 96 pitch: +5semitones warp: {warp_tag}
}}
"#
        );
        let mut rt = AudioRuntime::new(SR as f32);
        rt.sample_bank
            .insert(String::from("vowel.wav"), vowel_buf.clone());
        rt.load_graph(compile(&src).graph.expect("warped graph"), false);
        let dense = rt.context.state.node_id_to_dense[&rt.name_to_node_id["vox"]];
        let rt_sampler = rt.context.state.nodes[dense]
            .as_ref()
            .and_then(|n| n.as_any().downcast_ref::<SamplerNode>())
            .expect("SamplerNode");
        assert!(rt_sampler.voices.iter().all(|v| !v.vocoders.is_empty()));
        assert!(rt_sampler.scratch.vocoder_in.len() >= 1024 * 32);

        let mut sampler = SamplerNode::new(8);
        sampler.handle_load_sample(LoadSampleParams {
            note: 60,
            data: std::sync::Arc::new(vowel.clone()),
            sample_rate: Some(SR as f32),
            channels: Some(1),
            note_range: Some((0, 127)),
            velocity_range: None,
            base_bpm: Some(96.0),
            layer: 0,
        });
        let mut pool = AudioBufferPool::new();
        let warm = pool.get_audio_buffer_zeroed(256, 2);
        pool.return_audio_buffer(warm);
        let mut batch = DataBatch::with_capacity_and_pool(8, &mut pool);
        let ctx = ProcessContext::new(SR as f32, 2, 10_000);

        let (peak, allocs, deallocs) = measure_thread_allocs(|| {
            let _rt = RealTimeGuard::new();
            sampler.set_parameter("time_stretch", DataValue::Control(stretch_param));
            sampler.set_parameter("speed", DataValue::Control(1.25));
            sampler.set_parameter("pitch_offset", DataValue::Control(5.0));
            sampler.handle_message(GraphMessage::TriggerNote {
                note: 60,
                velocity: 0.9,
            });
            let mut max_abs = 0.0_f32;
            for _ in 0..32 {
                batch.clear(&mut pool);
                let mut out_b =
                    sampler.process_buffer(core::mem::take(&mut batch), 256, &mut pool, &ctx);
                if let Some(DataValue::Audio(buf)) = out_b.pop() {
                    for &s in buf.as_raw() {
                        assert!(s.is_finite());
                        max_abs = max_abs.max(s.abs());
                    }
                    pool.return_audio_buffer(buf);
                }
                batch = out_b;
            }
            max_abs
        });
        assert_eq!(
            (allocs, deallocs),
            (0, 0),
            "{warp_tag} RT allocs={allocs}, deallocs={deallocs}"
        );
        assert!(
            peak > 0.02,
            "{warp_tag} must render audible output, got {peak}"
        );
    }

    // 3B. True liftered cepstral `#complex_pro` preserves vocal formants in both ElastiqueStretch & WarpKernel
    let pitch_ratio = 2.0_f32.powf(7.0 / 12.0);
    let (mut raw_pv, mut pro_pv) = (
        ElastiqueStretch::<Fft2048>::new(512),
        ElastiqueStretch::<Fft2048>::new(512),
    );
    let (mut out_raw, mut out_pro) = (vec![0.0_f32; vowel.len()], vec![0.0_f32; vowel.len()]);
    raw_pv.process_block(&vowel, &mut out_raw, 1.0, pitch_ratio, false);
    pro_pv.process_block(&vowel, &mut out_pro, 1.0, pitch_ratio, true);

    let win = 8192..24576;
    let orig_env = measure_band_log_envelope(&vowel[win.clone()]);
    let rmse = |a: &[f64], b: &[f64]| -> f64 {
        (a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f64>() / (a.len() as f64)).sqrt()
    };
    let raw_err = rmse(&orig_env, &measure_band_log_envelope(&out_raw[win.clone()]));
    let pro_err = rmse(&orig_env, &measure_band_log_envelope(&out_pro[win.clone()]));
    assert!(
        pro_err < raw_err * 0.65,
        "ElastiqueStretch cepstral err={pro_err:.3} vs raw={raw_err:.3}"
    );

    let (mut w_raw, mut w_pro) = (
        ComplexPolyphonicPhaseVocoderKernel::new(),
        FormantTextureWarpKernel::new(),
    );
    let (mut wr_out, mut wp_out) = (vec![0.0_f32; vowel.len()], vec![0.0_f32; vowel.len()]);
    let ((), wa, wd) = measure_thread_allocs(|| {
        w_raw.process_block(
            &vowel,
            &mut wr_out,
            (1.0, 1.0),
            (pitch_ratio, pitch_ratio),
            false,
        );
        w_pro.process_block(
            &vowel,
            &mut wp_out,
            (1.0, 1.0),
            (pitch_ratio, pitch_ratio),
            true,
        );
    });
    assert_eq!((wa, wd), (0, 0));
    let wr_err = rmse(&orig_env, &measure_band_log_envelope(&wr_out[win.clone()]));
    let wp_err = rmse(&orig_env, &measure_band_log_envelope(&wp_out[win]));
    assert!(
        wp_err < wr_err * 0.70,
        "FormantTextureWarpKernel cepstral err={wp_err:.3} vs raw={wr_err:.3}"
    );

    // 3C. Piecewise `WarpMarker` mapping (`source_beat -> target_beat`) across playback & mid-clip seek
    let mut transients = vec![0.0_f32; 4 * SPB];
    for &(sb, freq) in &[(0.5_f64, 1000.0_f64), (2.0, 1500.0), (3.0, 2000.0)] {
        let start = (sb * SPB as f64) as usize;
        for i in 0..720 {
            let w = (0.5 - 0.5 * (TAU * (i as f64) / 719.0).cos()) as f32;
            transients[start + i] =
                (TAU * freq * (i as f64) / f64::from(SR)).sin() as f32 * w * 0.9;
        }
    }
    let wm_src = r#"bpm: 120
drm = Audio(warp: #beats)
song {
    drm 1 "trans.wav" dur: 1bar warp: #beats warp_markers: "0->0, 0.5->1.25, 2.0->2.0, 3.0->3.5, 4.0->4.0"
}
"#;
    let wm_c = compile(wm_src);
    assert!(
        wm_c.diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "{:?}",
        wm_c.diagnostics
    );
    let mut wrt = AudioRuntime::new(SR as f32);
    wrt.sample_bank.insert(
        String::from("trans.wav"),
        SampleBuffer {
            data: transients,
            sample_rate: SR as f32,
            channels: 1,
            slices: Vec::new(),
        },
    );
    wrt.load_graph(wm_c.graph.expect("wm graph"), false);
    let (wl, _) = wrt.render_offline(2.0);
    let peak_in = |s: &[f32], b0: f64, b1: f64| -> (f64, f32) {
        let i0 = (b0 * SPB as f64) as usize;
        let i1 = ((b1 * SPB as f64) as usize).min(s.len());
        let (bi, bv) = s[i0..i1]
            .iter()
            .enumerate()
            .fold((i0, 0.0_f32), |(mi, mv), (k, &v)| {
                if v.abs() > mv {
                    (i0 + k, v.abs())
                } else {
                    (mi, mv)
                }
            });
        (bi as f64 / SPB as f64, bv)
    };
    let (_, old_p) = peak_in(&wl, 0.4, 0.7);
    let (h1_b, h1_p) = peak_in(&wl, 1.0, 1.6);
    let (h2_b, h2_p) = peak_in(&wl, 1.8, 2.3);
    let (h3_b, h3_p) = peak_in(&wl, 3.2, 3.8);
    assert!(old_p < 0.05 && h1_p > 0.25 && (h1_b - 1.25).abs() < 0.08);
    assert!(h2_p > 0.25 && (h2_b - 2.0).abs() < 0.08);
    assert!(h3_p > 0.25 && (h3_b - 3.5).abs() < 0.08);

    prepare_offline_runtime_window(&mut wrt, 3.25, 0.5);
    wrt.is_running = true;
    let mut seek_wm = Vec::with_capacity(SPB / 2);
    while seek_wm.len() < SPB / 2 {
        seek_wm.extend_from_slice(&wrt.process_block(128).0);
    }
    let (rel_b, seek_p) = peak_in(&seek_wm, 0.0, 0.5);
    assert!(
        seek_p > 0.25 && (rel_b - 0.25).abs() < 0.08,
        "got +{rel_b:.3}b peak={seek_p:.3}"
    );
}

#[test]
fn m40_2_4_universal_invert_phase_and_prefader_sends_parity() {
    let base = r#"bpm: 120
lead = Saw(cutoff: 1800hz)
#part 1bar {
    lead [C4 E4 G4 B4]
}
mix {
    lead: -6db
}
"#;
    let inv = set_track_phase_invert_in_source(base, "lead", true).expect("invert_phase");
    let empty = BTreeMap::<String, SampleBuffer>::new();
    let assert_neg = |a: &[f32], b: &[f32], tol: f32, tag: &str| {
        let n = a.len().min(b.len());
        assert!(
            n > 4096 && a.iter().fold(0.0_f32, |m, s| m.max(s.abs())) > 0.05,
            "{tag}"
        );
        let diff = a[..n]
            .iter()
            .zip(&b[..n])
            .fold(0.0_f32, |m, (x, y)| m.max((x + y).abs()));
        assert!(diff < tol, "{tag}: |a+b|={diff} >= {tol}");
    };

    // 1. Native `AudioRuntime::load_graph` + 2. WAV + 3. Stem + 4. FLAC + 5. MP3 + 6. Bounce + 7. Freeze
    let ((_, nl, nr), (_, il, ir)) = (render_rt(base, &empty, 1.0), render_rt(&inv, &empty, 1.0));
    assert_neg(&nl, &il, 1.0e-5, "native L");
    assert_neg(&nr, &ir, 1.0e-5, "native R");
    for track in [None, Some("lead")] {
        let (pn, pi) = (
            render_win(base, &empty, track, 0.0, 2.0),
            render_win(&inv, &empty, track, 0.0, 2.0),
        );
        assert_neg(&pn.left, &pi.left, 1.0e-5, track.unwrap_or("master WAV"));
        if track.is_none() {
            for (format, name) in [
                (AudioExportFormat::Wav, "WAV24"),
                (AudioExportFormat::Flac, "FLAC"),
            ] {
                let dither = AudioDitherMode::Off;
                let normalize = AudioNormalizationMode::Off;
                let opts = AudioExportMasteringOptions {
                    format,
                    sample_rate: SR,
                    bit_depth: 24,
                    dither,
                    normalize,
                };
                let (bn, (mn, _)) =
                    encode_mastered_stereo_audio(&pn.left, &pn.right, opts).expect("n");
                let (bi, (mi, _)) =
                    encode_mastered_stereo_audio(&pi.left, &pi.right, opts).expect("i");
                assert!(!bn.is_empty() && !bi.is_empty() && bn != bi);
                assert_neg(&mn, &mi, 1.0e-5, name);
            }
        }
    }
    let bp = BounceInPlaceParams {
        track_id: "lead".into(),
        duration_beats: 2.0,
        sample_rate: SR,
        bpm: 120.0,
        meter_bpb: 4.0,
        ..BounceInPlaceParams::default()
    };
    let bn = wav_pcm(
        &bounce_clip_in_place_with_samples(base, &bp, &empty)
            .expect("bn")
            .wav_bytes,
    );
    let bi = wav_pcm(
        &bounce_clip_in_place_with_samples(&inv, &bp, &empty)
            .expect("bi")
            .wav_bytes,
    );
    assert_neg(&bn, &bi, 1.0e-4, "bounce_in_place");
    let frz_n = freeze_track_with_rendered_stem(base, "lead", None, SR, &empty).expect("fn");
    let frz_i = freeze_track_with_rendered_stem(&inv, "lead", None, SR, &empty).expect("fi");
    let mk_fb = |p: String, b: &[u8]| {
        BTreeMap::from([(p, decode_wav_bytes_to_sample_buffer(b).expect("d"))])
    };
    let (_, fn_rep_l, fn_rep_r) = render_rt(
        &frz_n.new_source,
        &mk_fb(frz_n.wav_path, &frz_n.wav_bytes),
        1.0,
    );
    let (_, fi_rep_l, fi_rep_r) = render_rt(
        &frz_i.new_source,
        &mk_fb(frz_i.wav_path, &frz_i.wav_bytes),
        1.0,
    );
    assert_neg(&fn_rep_l, &fi_rep_l, 1.0e-5, "Frozen replay L polarity");
    assert_neg(&fn_rep_r, &fi_rep_r, 1.0e-5, "Frozen replay R polarity");
    let frz_db = (20.0 * (rms_slice(&fi_rep_l[512..]) / rms_slice(&nl[512..])).log10()).abs();
    let sum_v: Vec<f32> = nl[512..]
        .iter()
        .zip(&fi_rep_l[512..])
        .map(|(x, y)| x + y)
        .collect();
    assert!(frz_db < 0.05 && rms_slice(&sum_v) < rms_slice(&nl[512..]) * 0.05);

    // 8. Pre-fader send at FULL level for fader = -60 dB and -inf dB (native, offline, & bus stem)
    let sb = r#"bpm: 120
send_1 = Amplifier(gain: 1.0)
lead = Sine()
#p 1bar {
    lead [A4:1bar]
}
mix {
    lead: 0db
    send_1: 0db
}
"#;
    for fader_db in [-60.0_f64, f64::NEG_INFINITY] {
        let m = TrackMixMutation {
            volume_db: Some(fader_db),
            sends: vec![("send_1".into(), 0.0)],
            ..TrackMixMutation::default()
        };
        let post = update_mix_row(sb, "lead", &m).expect("mix");
        let pre = set_track_send_pre_fader_in_source(&post, "lead", "send_1", true).expect("pre");
        let (po_rms, pr_rms) = (
            rms_slice(&render_rt(&post, &empty, 1.0).1),
            rms_slice(&render_rt(&pre, &empty, 1.0).1),
        );
        assert!(
            pr_rms > 0.10 && pr_rms > po_rms * 100.0,
            "{fader_db}: pre={pr_rms} post={po_rms}"
        );
        assert!(rms_slice(&render_win(&pre, &empty, Some("send_1"), 0.0, 2.0).left) > 0.10);
    }
}

#[test]
fn m40_2_5_full_song_32bit_float_freeze_unfreeze_tail_and_error_rollback() {
    // 8x #verse (4 bars) = 32 bars (128 beats) + 2 bars reverb tail (8 beats) = 34 bars (136 beats)
    let song = r#"bpm: 120
lead = Saw(cutoff: 1800hz).reverb(decay: 0.88, mix: 0.45)
bass = Sine()
#verse 4bars {
    lead [C4 _ E4 _ G4 _ B4 _ C5 _ G4 _ E4 _ C4 _]
    bass [C2:4bars]
}
song {
    #verse x8
}
"#;
    let dur = compute_track_freeze_duration(song, "lead");
    assert!((dur.arrangement_beats - 128.0).abs() < 1e-6 && (dur.tail_beats - 8.0).abs() < 1e-6);
    assert!((dur.total_beats - 136.0).abs() < 1e-6 && (dur.total_bars - 34.0).abs() < 1e-6);

    let empty: [(&String, &SampleBuffer); 0] = [];
    let frozen = freeze_track_with_rendered_stem(song, "lead", None, SR, empty).expect("freeze");
    assert_eq!(frozen.wav_path, "audio/freeze/lead.wav");
    assert!(frozen.new_source.contains("dur: 34bars"));
    assert_eq!(wav_format_tag_and_bits(&frozen.wav_bytes), (3, 2, 32, SR));
    let dec = decode_wav_bytes_to_sample_buffer(&frozen.wav_bytes).expect("decode");
    assert_eq!(dec.data.len() / 2, 136 * SPB);
    assert!(rms_slice(&dec.data[0..4 * SPB * 2]) > 0.03);
    assert!(rms_slice(&dec.data[124 * SPB * 2..128 * SPB * 2]) > 0.03);
    assert!(rms_slice(&dec.data[128 * SPB * 2..130 * SPB * 2]) > 1.0e-3);

    let unfrz = unfreeze_track_with_retired_path(&frozen.new_source, "lead").expect("unfreeze");
    assert_eq!(
        unfrz.retired_wav_path.as_deref(),
        Some("audio/freeze/lead.wav")
    );
    assert_eq!(unfrz.edit.new_source, song);

    // Error rollback on missing sample leaves caller untouched
    let broken = r#"bpm: 120
vox = Sample("missing_404.wav")
#a 1bar {
    vox [C4]
}
"#;
    let err =
        freeze_track_with_rendered_stem(broken, "vox", None, SR, empty).expect_err("must fail");
    assert!(err.contains("Cannot freeze track"), "{err}");

    let st = TestStudio::new();
    st.load(
        r#"bpm: 120
lead = Saw(cutoff: 1500hz).delay(time: 0.25, feedback: 0.4, mix: 0.35)
#v 2bars {
    lead [C4 E4 G4 B4]
}
song {
    #v x2
}
"#,
    );
    assert!(st.dispatch_ok(r#"{"event_kind":"freeze_track","track_id":"lead"}"#));
    let dwav = st.dir.path().join("audio/freeze/lead.wav");
    assert_eq!(
        wav_format_tag_and_bits(&std::fs::read(&dwav).expect("w")),
        (3, 2, 32, SR)
    );
    assert!(!st.dispatch_ok(r#"{"event_kind":"freeze_track","track_id":"ghost"}"#));
    assert!(st.dispatch_ok(r#"{"event_kind":"unfreeze_track","track_id":"lead"}"#));
    assert!(
        !dwav.exists(),
        "UnfreezeTrack must purge retired frozen WAV"
    );

    let cst = TestStudio::new();
    std::fs::create_dir_all(cst.dir.path().join("samples")).expect("mkdir");
    let wav32 = |v: f32| encode_wav_bytes(&vec![v; 2 * SPB], 2, SR, WavEncodingFormat::Float32).0;
    std::fs::write(cst.dir.path().join("samples/ca.wav"), wav32(0.4)).expect("ca");
    std::fs::write(cst.dir.path().join("samples/cb.wav"), wav32(0.25)).expect("cb");
    cst.load(
        r#"bpm: 120
vox = Audio()
song {
    vox 1 "samples/ca.wav" dur: 1beat name: "a"
    vox 1.3 "samples/cb.wav" dur: 1beat name: "b"
}
"#,
    );
    assert!(cst.dispatch_ok(r#"{"event_kind":"consolidate_selection","track_id":"vox"}"#));
    let cwav = cst.dir.path().join("audio/consolidated/vox_0b_3b.wav");
    assert_eq!(
        wav_format_tag_and_bits(&std::fs::read(&cwav).expect("w")),
        (3, 2, 32, SR)
    );
}

#[test]
fn m40_2_6_baseline_safe_undo_multi_edit_ot_op_id_and_clean_ws_handshake() {
    let st = TestStudio::new();
    let jexec =
        |cmd: &str| serde_json::from_str::<serde_json::Value>(&st.exec_str(cmd)).expect("js");
    let n_inst = |v: &serde_json::Value| {
        extract_document_lens(
            v["code"]
                .as_str()
                .or_else(|| v["studio_state"]["code_text"].as_str())
                .expect("code"),
        )
        .instruments
        .len()
    };
    let ev = |k: &str| jexec(&format!(r#"{{"cmd":"dispatch_studio_event","event":{k}}}"#));
    let baseline = n_inst(&jexec(r#"{"cmd":"get_studio_state"}"#));
    assert!(
        baseline >= 6,
        "default starter must expose >= 6 instruments"
    );
    assert_eq!(n_inst(&ev(r#"{"event_kind":"jj_undo"}"#)), baseline);
    assert_eq!(
        n_inst(&ev(r#"{"event_kind":"duplicate_track","track_id":"lead"}"#)),
        baseline + 1
    );
    for press in 1..=3 {
        let u = ev(r#"{"event_kind":"jj_undo"}"#);
        assert_eq!(
            n_inst(&u),
            baseline,
            "undo #{press} must hold {baseline}-track baseline"
        );
    }
    assert_eq!(n_inst(&ev(r#"{"event_kind":"redo"}"#)), baseline + 1);
    assert_eq!(n_inst(&ev(r#"{"event_kind":"jj_undo"}"#)), baseline);
    assert_eq!(
        n_inst(&ev(r#"{"event_kind":"jj_restore_op","op_id":0}"#)),
        baseline
    );

    // 6B. Exact 3-edit & 5-edit sequential Diamond-OT convergence + strict `op_id` verification
    let base = r#"bpm: 120
lead = Saw()
bass = Sine()
pad = Tri()
"#;
    let mut local_doc = String::from(base);
    let sp = local_doc.find("Saw").expect("s");
    local_doc.replace_range(sp..sp + 3, "PolySynth");
    let bp = local_doc.find("120").expect("b");
    local_doc.replace_range(bp..bp + 3, "128.5");
    let ip = local_doc.find("Sine").expect("i");
    local_doc.replace_range(ip..ip + 4, "FmSynth");
    let p3 = vec![
        pending_edit("op_2_saw", 1, sp, sp + 3, "PolySynth"),
        pending_edit("op_1_bpm", 1, bp, bp + 3, "128.5"),
        pending_edit("op_3_sine", 1, ip, ip + 4, "FmSynth"),
    ];
    let hdr = "// session header\n";
    let r2 = format!("{hdr}{base}");
    let exp = r#"// session header
bpm: 128.5
lead = PolySynth()
bass = FmSynth()
pad = Tri()
"#;
    let o2 = rebase_op(&r2, 2, "peer_bob", (0, 0, hdr.len()), "bob_1", &p3);
    assert!(
        o2.acked_op_ids.is_empty()
            && o2.rebased_pending_edits.len() == 3
            && o2.composed_source == exp
    );

    // Same-peer edit with foreign `op_id` MUST NOT retire any queued local edit
    let mut cur_src = format!("{r2}// tab2\n");
    let exp_tab = format!("{exp}// tab2\n");
    let o3 = rebase_op(
        &cur_src,
        3,
        "peer_alice",
        (r2.len(), r2.len(), 8),
        "other_tab",
        &o2.rebased_pending_edits,
    );
    assert!(
        o3.acked_op_ids.is_empty()
            && o3.rebased_pending_edits.len() == 3
            && o3.composed_source == exp_tab
    );

    // Out-of-order echo of `op_1_bpm` (idx 1), then `op_2_saw`, then `op_3_sine` -> exact convergence!
    let mut rem = o3.rebased_pending_edits;
    for (rev, op_id, old, rep) in [
        (4_u64, "op_1_bpm", "120", "128.5"),
        (5, "op_2_saw", "Saw", "PolySynth"),
        (6, "op_3_sine", "Sine", "FmSynth"),
    ] {
        let pos = cur_src.find(old).expect("token on server");
        cur_src.replace_range(pos..pos + old.len(), rep);
        let out = rebase_op(
            &cur_src,
            rev,
            "peer_alice",
            (pos, pos + old.len(), rep.len()),
            op_id,
            &rem,
        );
        assert_eq!(out.acked_op_ids, vec![String::from(op_id)]);
        assert_eq!(out.composed_source, exp_tab);
        rem = out.rebased_pending_edits;
    }
    assert_eq!(rem, Vec::<PendingLocalEdit>::new());

    // 5 rapid sequential chained edits directly rebased via Diamond OT (zero pre-normalization!)
    let mut seq = String::from("a=1\nb=2\nc=3\nd=4\ne=5\n");
    let mut chained = Vec::new();
    for (i, (old, rep)) in [
        ("1", "100"),
        ("2", "2000"),
        ("3", "30"),
        ("4", "40000"),
        ("5", "5"),
    ]
    .into_iter()
    .enumerate()
    {
        let p = seq.find(&format!("={old}\n")).expect("pos") + 1;
        chained.push(pending_edit(&format!("seq_{i}"), 1, p, p + old.len(), rep));
        seq.replace_range(p..p + old.len(), rep);
    }
    let o_seq = rebase_op(
        "// top\na=1\nb=2\nc=3\nd=4\ne=5\n",
        2,
        "peer_bob",
        (0, 0, 7),
        "b5",
        &chained,
    );
    assert_eq!(o_seq.composed_source, format!("// top\n{seq}"));

    // 6C. RFC 6455 clean WebSocket handshake on `/ws/session/<id>` (`submit_edit` + <=125B CloseFrame)
    let ws_tmp = tempfile::tempdir().expect("ws tmp");
    let manager =
        CollabSessionManager::new(SessionStorageBackend::new(ws_tmp.path(), None).expect("db"));
    manager
        .create_or_get_session(Some("m40share0001"), Some("M40 Share"), None)
        .expect("session");
    let server = CollabServerHandle::try_spawn("127.0.0.1:0", manager.clone()).expect("ws server");
    let addr = server.local_addr();
    let mut sock = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).expect("tcp");
    sock.set_read_timeout(Some(Duration::from_secs(3)))
        .expect("timeout");
    sock.write_all(
        format!(
            "GET /ws/session/m40share0001 HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )
        .as_bytes(),
    )
    .expect("upgrade");

    let (mut raw, mut buf) = (Vec::new(), [0_u8; 4096]);
    let hdr_end = loop {
        let n = sock.read(&mut buf).expect("read");
        assert!(n > 0);
        raw.extend_from_slice(&buf[..n]);
        if let Some(p) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    assert!(
        std::str::from_utf8(&raw[..hdr_end])
            .expect("utf8")
            .starts_with("HTTP/1.1 101")
    );

    let read_frame = |s: &mut TcpStream, stash: &mut Vec<u8>| -> (u8, u8, Vec<u8>) {
        let ensure = |st: &mut TcpStream, b: &mut Vec<u8>, need: usize| {
            let mut tb = [0_u8; 4096];
            while b.len() < need {
                let n = st.read(&mut tb).expect("ws read");
                assert!(n > 0);
                b.extend_from_slice(&tb[..n]);
            }
        };
        ensure(s, stash, 2);
        let (b0, b1) = (stash[0], stash[1]);
        assert!(
            b0 & 0x70 == 0 && b1 & 0x80 == 0,
            "invalid WS header {b0:#x} {b1:#x}"
        );
        let len7 = b1 & 0x7F;
        let (hl, pl) = if len7 <= 125 {
            (2usize, usize::from(len7))
        } else if len7 == 126 {
            ensure(s, stash, 4);
            (4, usize::from(u16::from_be_bytes([stash[2], stash[3]])))
        } else {
            ensure(s, stash, 10);
            let n = u64::from_be_bytes(stash[2..10].try_into().expect("8b"));
            (10, n as usize)
        };
        ensure(s, stash, hl + pl);
        let payload = stash[hl..hl + pl].to_vec();
        stash.drain(..hl + pl);
        (b0 & 0x0F, len7, payload)
    };
    let send_masked = |s: &mut TcpStream, txt: &str| {
        let mask = [0x37_u8, 0xFA, 0x21, 0x3D];
        let bs = txt.as_bytes();
        let mut f = vec![0x81_u8];
        if bs.len() <= 125 {
            f.push(0x80 | (bs.len() as u8));
        } else {
            f.push(0x80 | 0x7E);
            f.extend_from_slice(&(bs.len() as u16).to_be_bytes());
        }
        f.extend_from_slice(&mask);
        f.extend(bs.iter().enumerate().map(|(i, &b)| b ^ mask[i & 3]));
        s.write_all(&f).expect("ws write");
    };

    let mut stash = raw[hdr_end..].to_vec();
    let (op0, _, init_p) = read_frame(&mut sock, &mut stash);
    let init_txt = std::str::from_utf8(&init_p).expect("utf8");
    assert!(op0 == 0x1 && init_txt.contains("session_state"));

    let shared = r#"bpm: 132
lead = Saw()
#main 1bar {
    lead [C4 E4 G4 B4]
}
"#;
    let code_js = serde_json::to_string(shared).expect("js");
    let msg = format!(
        "{{\"type\":\"submit_edit\",\"base_revision\":1,\"peer_id\":\"host\",\"new_source\":{code_js},\"description\":\"Share\"}}"
    );
    send_masked(&mut sock, &msg);
    let (op1, _, edit_p) = read_frame(&mut sock, &mut stash);
    let edit_txt = std::str::from_utf8(&edit_p).expect("utf8");
    assert!(op1 == 0x1 && edit_txt.contains("bpm: 132"));
    let stored = manager.get_session("m40share0001").expect("db").expect("s");
    assert_eq!(stored.source, shared);

    send_masked(&mut sock, r#"{"type":"totally_unknown_variant_xyz"}"#);
    let (cop, clen7, cpay) = read_frame(&mut sock, &mut stash);
    assert!(cop == 0x8 && clen7 <= 125 && cpay.len() <= 125);
    assert_eq!(u16::from_be_bytes([cpay[0], cpay[1]]), 1007);
    drop(server);
}
