use std::sync::Arc;

use tonband::{
    graph::{DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
    modules::{
        ChorusMode, ChorusNode, ModuleRegistry,
        master_bus::{
            MasterBusNode, MasterBusPreset, PRESET_TRANSPARENT_ID, TRANSPARENT_CEILING_DB,
        },
        names::{MODULE_CHORUS, MODULE_MASTER_BUS, MODULE_REVERB, MODULE_TAPE_EFFECT},
        reverb::{
            PARAM_DAMPING, PARAM_DECAY, PARAM_ER_LEVEL, PARAM_HIGH_DAMPING_HZ, PARAM_MIX,
            PARAM_MOD_DEPTH, PARAM_MODE, PARAM_PRE_DELAY, PARAM_RT60, PARAM_SIZE, PARAM_WIDTH,
            ReverbMode, ReverbNode, ReverbState,
        },
    },
};

use crate::{
    BLOCK_FRAMES, DB_PER_AMP_DECADE, DB_PER_POWER_DECADE, EPS, MAX_INLINE_NODE_BYTES,
    RT_AUDIT_BLOCKS, RT60_REL_TOL, RT60_SR_SPREAD_REL_TOL, SR_44K1, SR_48K, SR_96K, SR_192K,
    STANDARD_SRS, STEREO_CH, SUITE_LOCK, chorus_batch, count_rt_allocs, fill_stereo_sine, rms_f64,
    run_stereo_sine_blocks, set_params, spread_of, warm_pool,
};

/// Estimates `-60 dB` decay time from an impulse response via Schroeder backward integration.
fn estimate_schroeder_rt60(ir: &[f32], sr: f32, fit_lo_db: f64, fit_hi_db: f64) -> f64 {
    let mut edc = vec![0.0_f64; ir.len()];
    let mut acc = 0.0_f64;
    for (i, &s) in ir.iter().enumerate().rev() {
        let v = f64::from(s);
        acc += v * v;
        edc[i] = acc;
    }
    let e0 = edc.first().copied().unwrap_or(0.0).max(EPS);
    let (mut n, mut sx, mut sy, mut sxx, mut sxy) = (0.0_f64, 0.0, 0.0, 0.0, 0.0);
    for (i, &e) in edc.iter().enumerate() {
        if e <= EPS {
            break;
        }
        let db = DB_PER_POWER_DECADE * (e / e0).log10();
        if db <= fit_hi_db && db >= fit_lo_db {
            let t = (i as f64) / f64::from(sr);
            n += 1.0;
            sx += t;
            sy += db;
            sxx += t * t;
            sxy += t * db;
        }
    }
    let denom = n * sxx - sx * sx;
    assert!(
        n > 20.0 && denom.abs() > EPS,
        "Insufficient EDC samples for RT60 fit (n={n})"
    );
    let slope_db_per_sec = (n * sxy - sx * sy) / denom;
    -60.0 / slope_db_per_sec
}

fn render_reverb_ir(node: &mut ReverbNode, sr: f32, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
    let ctx = ProcessContext::new(sr, STEREO_CH, 0);
    let blocks = (((sr * duration_secs) as usize) / BLOCK_FRAMES).max(2);
    let mut left = Vec::with_capacity(blocks * BLOCK_FRAMES);
    let mut right = Vec::with_capacity(blocks * BLOCK_FRAMES);
    for blk in 0..blocks {
        let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
        if blk == 0 {
            in_buf.as_raw_mut()[0] = 1.0;
            in_buf.as_raw_mut()[1] = 1.0;
        }
        let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
        batch.push(DataValue::Audio(in_buf));
        let mut out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        if let Some(ob) = out.take_audio(0, &mut pool) {
            for pair in ob.as_raw().as_chunks::<2>().0 {
                left.push(pair[0]);
                right.push(pair[1]);
            }
            pool.return_audio_buffer(ob);
        }
    }
    (left, right)
}

#[test]
fn test_ml84_reverb_rt60_physical_accuracy_and_legacy_decay_preservation() {
    let _lock = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert!(core::mem::size_of::<ReverbNode>() <= MAX_INLINE_NODE_BYTES);
    for &target_rt60 in &[0.5_f32, 1.5, 4.0] {
        let mut measured_srs = Vec::new();
        let render_secs = (target_rt60 * 1.15).max(0.8);
        for &sr in &STANDARD_SRS {
            let mut rev = ReverbNode::default();
            rev.activate(f64::from(sr), BLOCK_FRAMES);
            let p = [
                (PARAM_MIX, 1.0),
                (PARAM_PRE_DELAY, 0.0),
                (PARAM_DAMPING, 0.15),
                (PARAM_HIGH_DAMPING_HZ, 16_000.0),
                (PARAM_MOD_DEPTH, 0.0),
                (PARAM_RT60, target_rt60),
            ];
            set_params(&mut rev, &p);
            let (ir_l, _) = render_reverb_ir(&mut rev, sr, render_secs);
            let measured = estimate_schroeder_rt60(&ir_l[(sr * 0.04) as usize..], sr, -35.0, -5.0);
            let rel_err = ((measured - f64::from(target_rt60)) / f64::from(target_rt60)).abs();
            assert!(
                rel_err <= RT60_REL_TOL,
                "{target_rt60}s @{sr}: {measured:.3}s"
            );
            measured_srs.push(measured);
        }
        assert!(spread_of(&measured_srs) / f64::from(target_rt60) <= RT60_SR_SPREAD_REL_TOL);
    }
    let render_legacy = |rt60_val: f32| {
        let mut r = ReverbNode::default();
        r.activate(f64::from(SR_48K), BLOCK_FRAMES);
        set_params(&mut r, &[(PARAM_DECAY, 0.77), (PARAM_RT60, rt60_val)]);
        render_reverb_ir(&mut r, SR_48K, 0.3).0
    };
    assert_eq!(render_legacy(0.0), render_legacy(0.009));
}

#[test]
fn test_ml84_reverb_size_early_reflections_plate_gated_and_zero_rt_alloc() {
    let _lock = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(ReverbMode::Plate as u8, 3);
    assert_eq!(ReverbMode::Gated as u8, 4);

    let mut rev_er = ReverbNode::default();
    rev_er.activate(f64::from(SR_48K), BLOCK_FRAMES);
    set_params(
        &mut rev_er,
        &[
            (PARAM_MIX, 1.0),
            (PARAM_PRE_DELAY, 0.0),
            (PARAM_ER_LEVEL, 0.85),
        ],
    );
    let (er_l, er_r) = render_reverb_ir(&mut rev_er, SR_48K, 0.12);
    let (w7, w22) = ((0.007 * SR_48K) as usize, (0.022 * SR_48K) as usize);
    let lr_asym: f64 = er_l[w7..w22]
        .iter()
        .zip(&er_r[w7..w22])
        .map(|(&l, &r)| f64::from((l - r).abs()))
        .sum();
    assert!(rms_f64(&er_l[w7..w22]) > 0.02 && lr_asym > 0.5);

    let make_mode_ir = |mode: ReverbMode| -> Vec<f32> {
        let mut r = ReverbNode::default();
        r.activate(f64::from(SR_48K), BLOCK_FRAMES);
        let p = [
            (PARAM_MODE, f32::from(mode as u8)),
            (PARAM_MIX, 1.0),
            (PARAM_PRE_DELAY, 0.0),
            (PARAM_DAMPING, 0.55),
            (PARAM_RT60, 1.4),
        ];
        set_params(&mut r, &p);
        render_reverb_ir(&mut r, SR_48K, 0.5).0
    };
    let (ir_fdn, ir_plate) = (
        make_mode_ir(ReverbMode::Fdn),
        make_mode_ir(ReverbMode::Plate),
    );
    let w_28ms = (0.028 * SR_48K) as usize;
    let dens = |ir: &[f32]| ir[..w_28ms].iter().filter(|&&s| s.abs() > 2e-3).count();
    assert!(
        dens(&ir_plate) > dens(&ir_fdn)
            && rms_f64(&ir_plate[..w_28ms]) > rms_f64(&ir_fdn[..w_28ms]) * 1.15
    );
    let hf_ratio = |ir: &[f32]| -> f64 {
        let seg = &ir[(0.05 * SR_48K) as usize..(0.30 * SR_48K) as usize];
        let diff_sq: f64 = seg.windows(2).map(|w| f64::from(w[1] - w[0]).powi(2)).sum();
        diff_sq
            / seg
                .iter()
                .map(|&s| f64::from(s).powi(2))
                .sum::<f64>()
                .max(EPS)
    };
    assert!(hf_ratio(&ir_plate) > hf_ratio(&ir_fdn) * 1.15);

    let run_gated = |rt60: f32, decay: f32| -> Vec<f32> {
        let mut g = ReverbNode::default();
        g.activate(f64::from(SR_48K), BLOCK_FRAMES);
        let p = [
            (PARAM_MODE, 4.0),
            (PARAM_MIX, 1.0),
            (PARAM_PRE_DELAY, 0.0),
            (PARAM_RT60, rt60),
            (PARAM_DECAY, decay),
        ];
        set_params(&mut g, &p);
        let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
        let ctx = ProcessContext::new(SR_48K, STEREO_CH, 0);
        let mut out_l = Vec::new();
        for blk in 0..140 {
            let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
            if blk == 0 {
                for (i, p) in b.as_raw_mut().as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    let s = 0.75 * ((i as f32) * 0.37).sin();
                    *p = [s, -s * 0.9];
                }
            }
            let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
            batch.push(DataValue::Audio(b));
            let mut res = g.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(ob) = res.take_audio(0, &mut pool) {
                out_l.extend(ob.as_raw().iter().step_by(2).copied());
                pool.return_audio_buffer(ob);
            }
        }
        out_l
    };
    let g_rt60 = run_gated(0.18, 0.5);
    let hold_rms = rms_f64(&g_rt60[(0.04 * SR_48K) as usize..(0.16 * SR_48K) as usize]);
    let dead_peak = g_rt60[(0.24 * SR_48K) as usize..]
        .iter()
        .fold(0.0_f32, |a, &s| a.max(s.abs()));
    let close_seam = g_rt60[(0.17 * SR_48K) as usize..(0.24 * SR_48K) as usize]
        .windows(2)
        .fold(0.0_f32, |a, w| a.max((w[1] - w[0]).abs()));
    assert!(hold_rms > 0.02 && dead_peak < 1e-6 && close_seam < 0.25);

    let g_dec = run_gated(0.0, 0.5);
    assert!(rms_f64(&g_dec[(0.22 * SR_48K) as usize..(0.28 * SR_48K) as usize]) > 0.01);
    assert!(
        g_dec[(0.37 * SR_48K) as usize..]
            .iter()
            .all(|&s| s.abs() < 1e-6)
    );

    for (mode, sz) in [
        (ReverbMode::Fdn, 2.0_f32),
        (ReverbMode::Plate, 1.8),
        (ReverbMode::Gated, 1.5),
    ] {
        let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
        let ctx = ProcessContext::new(SR_96K, STEREO_CH, 0);
        let mut rev = ReverbNode::default();
        rev.activate(f64::from(SR_96K), BLOCK_FRAMES);
        let st = ReverbState {
            mode: f32::from(mode as u8),
            mix: 0.7,
            rt60: 1.2,
            size: sz,
            er_level: 0.6,
            ..ReverbState::default()
        };
        rev.handle_message(GraphMessage::Custom(Arc::new(st)));
        rev.set_parameter(PARAM_WIDTH, DataValue::Control(0.0));
        let mut spare = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut max_lr = 0.0_f32;
        let allocs = count_rt_allocs(|| {
            for blk in 0..RT_AUDIT_BLOCKS {
                let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
                if blk % 8 == 0 {
                    b.as_raw_mut()[..2].fill(0.5);
                }
                let mut inp = core::mem::replace(&mut spare, DataBatch::new(Vec::new()));
                inp.clear(&mut pool);
                inp.push(DataValue::Audio(b));
                let mut out = rev.process_buffer(inp, BLOCK_FRAMES, &mut pool, &ctx);
                if let Some(ab) = out[0].as_audio() {
                    for p in ab.as_raw().as_chunks::<2>().0 {
                        max_lr = max_lr.max((p[0] - p[1]).abs());
                    }
                }
                out.clear(&mut pool);
                spare = out;
            }
        });
        assert_eq!(allocs, 0, "Reverb({mode:?})@96k allocs={allocs}");
        assert!(max_lr <= 1e-6, "Reverb({mode:?}) max|L-R|={max_lr}");
    }
}

#[test]
fn test_ml84_master_bus_transparent_preset_audio_fidelity_and_registry_ssot() {
    let _lock = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(MasterBusPreset::Transparent as u8, 5);
    let mut bus = MasterBusNode::default();
    assert_eq!(bus.preset, 0.0);
    for id in 1..=4 {
        bus.set_parameter("preset", DataValue::Control(id as f32));
        assert_eq!(
            bus.get_parameter("preset"),
            Some(DataValue::Control(id as f32))
        );
    }
    bus.set_parameter("preset", DataValue::Control(PRESET_TRANSPARENT_ID));
    let zero_p = [
        "eq_low_gain",
        "eq_peak1_gain",
        "eq_peak2_gain",
        "eq_high_gain",
        "mono_off",
        "comp_makeup",
        "maximizer_drive",
    ];
    let one_p = ["exciter_off", "balance_off", "loudness_off", "mono_width"];
    for n in zero_p {
        assert_eq!(bus.get_parameter(n), Some(DataValue::Control(0.0)), "{n}");
    }
    for n in one_p {
        assert_eq!(bus.get_parameter(n), Some(DataValue::Control(1.0)), "{n}");
    }
    for &(name, want) in &[
        ("preset", 5.0),
        ("mono_crossover", 120.0),
        ("comp_thresh", -14.0),
        ("comp_ratio", 1.5),
        ("comp_attack", 25.0),
        ("comp_release", 160.0),
        ("comp_knee", 6.0),
        ("comp_sc_hpf", 110.0),
        ("limiter_ceiling", TRANSPARENT_CEILING_DB),
        ("maximizer_ceiling", TRANSPARENT_CEILING_DB),
    ] {
        assert_eq!(
            bus.get_parameter(name),
            Some(DataValue::Control(want)),
            "{name}"
        );
    }
    let amp = 0.08_f32;
    for &freq in &[250.0_f32, 1_000.0, 4_000.0, 12_000.0] {
        let mut node = MasterBusNode::default();
        node.activate(f64::from(SR_48K), BLOCK_FRAMES);
        node.set_parameter("preset", DataValue::Control(PRESET_TRANSPARENT_ID));
        let (out_l, _) = run_stereo_sine_blocks(&mut node, (SR_48K, freq, amp, 1.0), (32, 12));
        let gain_db = DB_PER_AMP_DECADE
            * (rms_f64(&out_l) / (f64::from(amp) / core::f64::consts::SQRT_2)).log10();
        assert!(
            gain_db.abs() < 0.35,
            "Transparent {freq}Hz: {gain_db:+.3}dB"
        );
    }

    // Hot 0 dBFS stereo tone respects the single clean -1.2 dB ceiling with 0 RT allocations.
    let mut lim_bus = MasterBusNode::default();
    lim_bus.activate(f64::from(SR_48K), BLOCK_FRAMES);
    lim_bus.set_parameter("preset", DataValue::Control(PRESET_TRANSPARENT_ID));
    let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
    let mut ctx = ProcessContext::new(SR_48K, STEREO_CH, 0);
    ctx.subsystem_mask = tonband::graph::RenderSubsystemMask::OFFLINE_AUDIO_VIDEO;
    let mut spare = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut steady_peak = 0.0_f32;
    for blk in 0..16 {
        let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
        fill_stereo_sine(b.as_raw_mut(), blk, SR_48K, 440.0, 1.0, 1.0);
        let inp = DataBatch::new(vec![DataValue::Audio(b)]);
        lim_bus
            .process_buffer(inp, BLOCK_FRAMES, &mut pool, &ctx)
            .clear(&mut pool);
    }
    let allocs = count_rt_allocs(|| {
        for blk in 16..(16 + RT_AUDIT_BLOCKS) {
            let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
            fill_stereo_sine(b.as_raw_mut(), blk, SR_48K, 440.0, 1.0, 1.0);
            let mut inp = core::mem::replace(&mut spare, DataBatch::new(Vec::new()));
            inp.clear(&mut pool);
            inp.push(DataValue::Audio(b));
            let mut res = lim_bus.process_buffer(inp, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(ab) = res[0].as_audio() {
                for &s in ab.as_raw() {
                    steady_peak = steady_peak.max(s.abs());
                }
            }
            res.clear(&mut pool);
            spare = res;
        }
    });
    assert_eq!(allocs, 0, "MasterBus(Transparent) allocs={allocs}");
    assert!(
        DB_PER_AMP_DECADE * f64::from(steady_peak).log10()
            <= f64::from(TRANSPARENT_CEILING_DB) + 0.25
    );

    let reg = ModuleRegistry::default();
    let reg_pairs = [
        (MODULE_TAPE_EFFECT, "head_bump"),
        (MODULE_CHORUS, "mode"),
        (MODULE_CHORUS, "warmth"),
        (MODULE_REVERB, "rt60"),
        (MODULE_REVERB, "size"),
        (MODULE_REVERB, "er_level"),
    ];
    for (m, p) in reg_pairs {
        assert!(reg.get_parameter_definition(m, p).is_some(), "{m}.{p}");
    }
    assert_eq!(
        reg.resolve_parameter_name(MODULE_TAPE_EFFECT, "bump"),
        "head_bump"
    );
    assert_eq!(reg.resolve_parameter_name(MODULE_REVERB, "size"), "size");
    assert_eq!(reg.resolve_canonical_name("dimension"), Some(MODULE_CHORUS));

    let find_enum = |module: &str, param: &str, tag: &str| -> Option<f32> {
        reg.get_parameter_definition(module, param)
            .and_then(|p| p.resolve_enum_tag(tag))
    };
    for &(m, p, tag, idx) in &[
        (MODULE_CHORUS, "mode", "#ensemble", 1.0_f32),
        (MODULE_CHORUS, "mode", "#dimension", 2.0),
        (MODULE_REVERB, "mode", "#plate", 3.0),
        (MODULE_REVERB, "mode", "#gated", 4.0),
        (MODULE_MASTER_BUS, "preset", "#transparent", 5.0),
        (MODULE_MASTER_BUS, "style", "#transparent", 5.0),
    ] {
        assert_eq!(find_enum(m, p, tag), Some(idx), "{m}.{p}({tag})");
    }
    for tag in ["#bbd", "#string", "#tri_phase"] {
        assert_eq!(find_enum(MODULE_CHORUS, "mode", tag), Some(1.0));
    }
    for tag in ["#spatial", "#cross", "#wide"] {
        assert_eq!(find_enum(MODULE_CHORUS, "mode", tag), Some(2.0));
    }
    let alias_names: Vec<&str> = <ChorusMode as tonband::graph::ParamEnum>::ALIASES
        .iter()
        .map(|&(a, _)| a)
        .collect();
    assert_eq!(alias_names.len(), 8);
    assert_eq!(&alias_names[2..5], ["bbd", "string", "tri_phase"]);
    assert_eq!(&alias_names[5..8], ["spatial", "cross", "wide"]);
    // 4. Preserve user override + SR-invariant MasterBus makeup smoother + 192 kHz Reverb ER/Plate tail.
    bus.set_parameter("eq_high_gain", DataValue::Control(1.5));
    bus.set_parameter("preset", DataValue::Control(PRESET_TRANSPARENT_ID));
    assert_eq!(
        bus.get_parameter("eq_high_gain"),
        Some(DataValue::Control(1.5))
    );
    bus.set_parameter("preset", DataValue::Control(1.0));
    assert_eq!(
        bus.get_parameter("balance_off"),
        Some(DataValue::Control(0.0))
    );
    for sr in [SR_44K1, SR_48K, SR_96K, SR_192K] {
        let mut mb = MasterBusNode::default();
        if (sr - SR_44K1).abs() > 1.0 {
            mb.activate_impl(f64::from(sr), BLOCK_FRAMES);
        }
        mb.comp_node.makeup_smoother.set_immediate(0.0);
        mb.comp_node.makeup_smoother.set_target(1.0);
        for _ in 0..(0.005 * sr).round() as usize {
            let _v = mb.comp_node.makeup_smoother.process();
        }
        assert!((mb.comp_node.makeup_smoother.current - (1.0 - (-1.0_f32).exp())).abs() < 0.01);
    }

    let mut rev192 = ReverbNode::default();
    rev192.activate(f64::from(SR_192K), BLOCK_FRAMES);
    set_params(
        &mut rev192,
        &[
            (PARAM_MIX, 1.0),
            (PARAM_DECAY, 0.0),
            (PARAM_SIZE, 2.0),
            (PARAM_ER_LEVEL, 1.0),
            (PARAM_PRE_DELAY, 200.0),
        ],
    );
    let (ir192, _) = render_reverb_ir(&mut rev192, SR_192K, 0.27);
    assert!(
        ir192[..38_400].iter().all(|&s| s == 0.0),
        "192k pre-delay wrapped"
    );
    assert!(
        ir192[50_400..50_900].iter().any(|&s| s.abs() > 0.05),
        "192k ER missing"
    );
    let mut p_tail = ReverbNode::default();
    p_tail.activate(f64::from(SR_48K), BLOCK_FRAMES);
    set_params(
        &mut p_tail,
        &[
            (PARAM_MODE, 3.0),
            (PARAM_MIX, 1.0),
            (PARAM_DECAY, 0.0),
            (PARAM_SIZE, 0.25),
            (PARAM_ER_LEVEL, 0.0),
            (PARAM_PRE_DELAY, 200.0),
        ],
    );
    let (pir_l, pir_r) = render_reverb_ir(&mut p_tail, SR_48K, 0.30);
    let tail_48 = p_tail.tail_samples_impl() as usize;
    assert!(
        pir_l[tail_48..]
            .iter()
            .chain(&pir_r[tail_48..])
            .all(|&s| s.abs() < 1e-3)
    );
}

#[test]
fn test_ml84_dimension_low_wobble_reverb_size_sweep_and_master_submono() {
    let _lock = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let measure_fm_sideband = |mode: ChorusMode| -> f64 {
        let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
        let ctx = ProcessContext::new(SR_48K, STEREO_CH, 0);
        let mut ch = ChorusNode::new();
        ch.activate(f64::from(SR_48K), BLOCK_FRAMES);
        let mut out_l = Vec::new();
        for blk in 0..200 {
            let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
            fill_stereo_sine(b.as_raw_mut(), blk, SR_48K, 1_000.0, 0.4, 1.0);
            let inp = chorus_batch(b, [2.0, 0.8, 1.0, f32::from(mode as u8), 0.0]);
            let mut res = ch.process_buffer(inp, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(ob) = res.take_audio(0, &mut pool) {
                if blk >= 20 {
                    out_l.extend(ob.as_raw().iter().step_by(2).copied());
                }
                pool.return_audio_buffer(ob);
            }
        }
        // Measure peak instantaneous pitch deviation (cents) via fractional rising zero-crossings.
        let mut crossings = Vec::new();
        for i in 1..out_l.len() {
            if out_l[i - 1] <= 0.0 && out_l[i] > 0.0 {
                let frac = f64::from(-out_l[i - 1]) / f64::from(out_l[i] - out_l[i - 1]).max(EPS);
                crossings.push((i - 1) as f64 + frac);
            }
        }
        crossings
            .windows(2)
            .map(|w| {
                let inst_hz = f64::from(SR_48K) / (w[1] - w[0]).max(EPS);
                (1_200.0 * (inst_hz / 1_000.0).log2()).abs()
            })
            .fold(0.0_f64, f64::max)
    };
    let dim_wobble = measure_fm_sideband(ChorusMode::Dimension);
    let cls_wobble = measure_fm_sideband(ChorusMode::Classic);
    assert!(
        dim_wobble < 15.0 && dim_wobble < cls_wobble * 0.4,
        "Dimension must have minimal pitch wobble (<15c) vs Classic: dim={dim_wobble:.2}c, classic={cls_wobble:.2}c"
    );

    // 2. Reverb size scales FDN + input diffusers monotonically and sweeps click-free mid-stream.
    let mut rev = ReverbNode::default();
    rev.activate(f64::from(SR_48K), BLOCK_FRAMES);
    let mut s_m = [(0usize, 0usize); 3];
    for (slot, &sz) in s_m.iter_mut().zip(&[0.4_f32, 1.0, 2.0]) {
        rev.set_parameter(PARAM_SIZE, DataValue::Control(sz));
        *slot = (rev.fdn.max_delay_len(), rev.fdn.diffuser_len_sum());
    }
    assert!(
        s_m[0].0 < s_m[1].0 && s_m[1].0 < s_m[2].0 && s_m[0].1 < s_m[1].1 && s_m[1].1 < s_m[2].1
    );

    let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, 0);
    rev.reset();
    set_params(&mut rev, &[(PARAM_MIX, 0.6), (PARAM_SIZE, 0.35)]);
    let (mut prev, mut max_step) = (0.0_f32, 0.0_f32);
    for blk in 0..24 {
        if blk == 12 {
            rev.set_parameter(PARAM_SIZE, DataValue::Control(1.9));
        }
        let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
        fill_stereo_sine(b.as_raw_mut(), blk, SR_48K, 330.0, 0.3, 1.0);
        let mut res = rev.process_buffer(
            DataBatch::new(vec![DataValue::Audio(b)]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        if let Some(ob) = res.take_audio(0, &mut pool) {
            for p in ob.as_raw().as_chunks::<2>().0 {
                if blk >= 11 {
                    max_step = max_step.max((p[0] - prev).abs());
                }
                prev = p[0];
            }
            pool.return_audio_buffer(ob);
        }
    }
    assert!(max_step < 0.25, "size jump: {max_step}");

    // 3. MasterBus Transparent collapses <120 Hz side energy to mono while preserving 1 kHz side.
    let measure_side_ratio = |freq: f32| -> f64 {
        let mut bus = MasterBusNode::default();
        bus.activate(f64::from(SR_48K), BLOCK_FRAMES);
        bus.set_parameter("preset", DataValue::Control(PRESET_TRANSPARENT_ID));
        let (ol, or) = run_stereo_sine_blocks(&mut bus, (SR_48K, freq, 0.08, -1.0), (32, 12));
        let side: Vec<f32> = ol.iter().zip(&or).map(|(&l, &r)| 0.5 * (l - r)).collect();
        rms_f64(&side) / (0.08 / core::f64::consts::SQRT_2)
    };
    let sub_side = measure_side_ratio(50.0);
    let mid_side = measure_side_ratio(1_500.0);
    assert!(
        sub_side < 0.12 && (mid_side - 1.0).abs() < 0.05,
        "{sub_side}/{mid_side}"
    );
}
