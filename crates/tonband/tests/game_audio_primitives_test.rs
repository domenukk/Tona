//! Verification tests for `tonband` AAA game-audio feature split & zero-alloc RT primitives.

use std::sync::Arc;

use tonband::{
    dsp::loudness_meter::LoudnessMeter,
    game_audio::{
        AdaptiveCommand, AdaptiveStemBus, AtmosphereConditions, HdrLoudnessWindow, HdrWindowConfig,
        Iso9613AirFilter, OcclusionCabinFilter, ParamAutomationCommand, PerceptualVoiceAllocator,
        QuantizeGrid, RampCurve, Spatial3dProcessor, SpatialBatchInputX4, SpatialListenerFrame,
        SpatialVoicePose, SpeedOfSoundDelay, StealPolicy, StemTransitionCommand, VoiceAllocOutcome,
        VoiceCategoryId, VoiceDescriptor, VoiceLifecycle, compute_spatial_batch_x4,
        iso9613_absorption_db_per_m, iso9613_equivalent_lpf_hz,
    },
    modules::registry::ModuleRegistry,
};

#[cfg(all(feature = "game-audio", not(feature = "all_modules")))]
#[test]
fn game_audio_feature_includes_synth_spatial_convolution_and_excludes_daw_bloat() {
    let reg = ModuleRegistry::default();
    for expected in [
        "ModalSynth",
        "Convolution",
        "Spatial3d",
        "AmbisonicsEncode",
        "Atmos",
        "EffectsProcessor",
        "ModEffect",
        "Mult",
        "Punch",
        "SpringReverb",
        "PitchShifter",
        "TrackBus",
        "PolySynth",
        "DrumMachine",
    ] {
        assert!(
            reg.resolve_canonical_name(expected).is_some(),
            "expected game-audio module '{expected}' to be registered"
        );
    }
    for excluded in [
        "Comping",
        "AudioIn",
        "SamplingRecorder",
        "ExpressionMap",
        "Visualizer",
        "WavefieldSynthesis",
        "Groove",
        "Tuning",
        "PitchLock",
        "DjRemixDeck",
        "DjMixer",
        "DjStems",
        "DjFilter",
        "Vocoder",
    ] {
        assert!(
            reg.resolve_canonical_name(excluded).is_none(),
            "DAW-only module '{excluded}' must be excluded when only game-audio is enabled"
        );
    }
}

#[cfg(feature = "all_modules")]
#[test]
fn all_modules_remains_backward_compatible_superset() {
    let reg = ModuleRegistry::default();
    for name in [
        "ModalSynth",
        "Convolution",
        "Spatial3d",
        "AmbisonicsEncode",
        "Atmos",
        "EffectsProcessor",
        "Comping",
        "Visualizer",
        "WavefieldSynthesis",
        "Groove",
        "PitchLock",
        "DjRemixDeck",
    ] {
        assert!(
            reg.resolve_canonical_name(name).is_some(),
            "all_modules must retain '{name}'"
        );
    }
}

#[cfg(feature = "convolution-ir")]
#[test]
fn convolution_precomputed_ir_swap_is_zero_alloc_and_simd_matches_scalar() {
    use num_complex::Complex;
    use tonband::{
        buffer_pool::TEST_MUTEX,
        graph::{AudioBufferPool, DataValue, GraphMessage, GraphNode, ProcessContext, Transport},
        modules::convolution::{
            CONV_FFT_SIZE, ConvolutionNode, ConvolutionSwapRequest, PartitionedIr, RoomIrSpec,
            simd_complex_mac,
        },
    };

    // 1. SIMD complex MAC exact parity against scalar complex arithmetic.
    let mut acc_simd = vec![Complex::new(0.25_f32, -0.5); CONV_FFT_SIZE];
    let mut acc_scalar = acc_simd.clone();
    let inp: Vec<Complex<f32>> = (0..CONV_FFT_SIZE)
        .map(|i| Complex::new((i as f32) * 0.001, -(i as f32) * 0.0005))
        .collect();
    let ir: Vec<Complex<f32>> = (0..CONV_FFT_SIZE)
        .map(|i| Complex::new(libm::cosf(i as f32 * 0.03), libm::sinf(i as f32 * 0.03)))
        .collect();
    simd_complex_mac(&mut acc_simd, &inp, &ir);
    for k in 0..CONV_FFT_SIZE {
        acc_scalar[k] += inp[k] * ir[k];
        assert!((acc_simd[k].re - acc_scalar[k].re).abs() < 1e-5);
        assert!((acc_simd[k].im - acc_scalar[k].im).abs() < 1e-5);
    }

    // 2. Off-RT pre-computed room IRs swapped wait-free via SPSC under RealTimeGuard.
    let cabin = Arc::new(PartitionedIr::from_room_spec(RoomIrSpec::vehicle_cabin(
        48_000.0,
    )));
    let alley = Arc::new(PartitionedIr::from_room_spec(RoomIrSpec::urban_alley(
        48_000.0,
    )));
    let tunnel = Arc::new(PartitionedIr::from_room_spec(RoomIrSpec::concrete_tunnel(
        48_000.0,
    )));
    assert!(!cabin.is_empty() && !alley.is_empty() && !tunnel.is_empty());

    let _lock = TEST_MUTEX.lock();
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(256);
    pool.set_expansion_policy(false);

    let mut node = ConvolutionNode::new_with_partitioned_ir(cabin);
    let (swap_tx, retire_rx) = node.attach_ir_swap_channel(4);
    let transport = Transport {
        playing: true,
        bpm: 120.0,
        ..Default::default()
    };
    let ctx = ProcessContext {
        sample_rate: 48_000.0,
        channels: 2,
        transport: &transport,
        ..Default::default()
    };

    // Enqueue alley swap with 512-sample equal-power crossfade.
    swap_tx
        .push(ConvolutionSwapRequest::new(alley).with_crossfade_samples(512))
        .expect("enqueue alley IR swap");

    let mut max_step = 0.0_f32;
    let mut prev_l = 0.0_f32;
    let mut energy = 0.0_f32;
    for blk in 0..8 {
        if blk == 4 {
            swap_tx
                .push(ConvolutionSwapRequest::new(tunnel.clone()).with_crossfade_samples(512))
                .expect("enqueue tunnel IR swap");
        }
        let mut audio = pool.get_audio_buffer_zeroed(256, 2);
        let raw = audio.as_raw_mut();
        for i in 0..256 {
            let phase = ((blk * 256 + i) as f32) * 0.05;
            let s = libm::sinf(phase) * 0.25;
            raw[i * 2] = s;
            raw[i * 2 + 1] = s;
        }
        let mut batch = pool.get_data_batch(2);
        batch.push(DataValue::Audio(audio));
        batch.push(DataValue::Control(0.8));

        let out_batch = {
            let _rt_guard = tonband::safety::RealTimeGuard::new();
            node.process_buffer(batch, 256, &mut pool, &ctx)
        };
        if let Some(DataValue::Audio(out_buf)) = out_batch.get(0) {
            let out_raw = out_buf.as_raw();
            for i in 0..256 {
                let l = out_raw[i * 2];
                assert!(l.is_finite(), "non-finite sample after IR swap");
                energy += l * l;
                if blk > 0 || i > 0 {
                    max_step = max_step.max((l - prev_l).abs());
                }
                prev_l = l;
            }
        }
        out_batch.return_to_pool(&mut pool);
    }
    assert!(energy > 1e-3, "expected audible convolved output");
    assert!(
        max_step < 0.5,
        "IR crossfade step discontinuity too large: {max_step}"
    );
    // Retired `Arc<PartitionedIr>`s are reclaimed off the audio thread.
    let mut retired_count = 0usize;
    while retire_rx.pop().is_some() {
        retired_count += 1;
    }
    assert!(
        retired_count >= 1,
        "expected at least one retired IR returned via SPSC"
    );

    // 3. Stereo interleaved LoadSample must also execute with zero heap allocation under guard.
    let stereo_ir = Arc::new(vec![0.1_f32; 2048]);
    {
        let _rt_guard = tonband::safety::RealTimeGuard::new();
        node.handle_message(GraphMessage::LoadSample {
            layer: 0,
            note: 60,
            data: stereo_ir,
            channels: Some(2),
            sample_rate: Some(48_000.0),
            note_range: None,
            velocity_range: None,
            base_bpm: None,
        });
    }
    node.drain_retired_irs();
}

#[test]
fn simd_spatial_3d_iso9613_occlusion_and_speed_of_sound_delay() {
    let cond = AtmosphereConditions {
        temperature_c: 28.0,
        relative_humidity_pct: 65.0,
        pressure_kpa: 101.325,
    };
    let a_1k = iso9613_absorption_db_per_m(1_000.0, cond);
    let a_8k = iso9613_absorption_db_per_m(8_000.0, cond);
    let a_16k = iso9613_absorption_db_per_m(16_000.0, cond);
    assert!(
        a_1k < a_8k && a_8k < a_16k,
        "ISO 9613-1 attenuation must increase with frequency: {a_1k}, {a_8k}, {a_16k}"
    );
    let fc_near = iso9613_equivalent_lpf_hz(5.0, cond);
    let fc_far = iso9613_equivalent_lpf_hz(120.0, cond);
    assert!(
        fc_far < fc_near,
        "farther source must have lower air-absorption cutoff: near={fc_near}, far={fc_far}"
    );

    // 4-wide SIMD batch spatial query.
    let listener = SpatialListenerFrame::default();
    let batch_in = SpatialBatchInputX4 {
        pos_x: [10.0, 0.0, 0.0, -20.0],
        pos_y: [0.0, 10.0, -10.0, 0.0],
        pos_z: [0.0, 0.0, 0.0, 0.0],
        vel_x: [-30.0, 0.0, 0.0, -30.0], // lane 0 approaching, lane 3 receding
        vel_y: [0.0; 4],
        vel_z: [0.0; 4],
        ref_distance_m: [1.0; 4],
        rolloff: [1.0; 4],
    };
    let out = compute_spatial_batch_x4(&listener, &batch_in, 343.0);
    assert!((out.distance_m[0] - 10.0).abs() < 1e-4);
    assert!((out.azimuth_rad[1] - core::f32::consts::FRAC_PI_2).abs() < 1e-4);
    assert!((out.azimuth_rad[2] + core::f32::consts::FRAC_PI_2).abs() < 1e-4);
    assert!(
        out.doppler_ratio[0] > 1.05,
        "approaching source pitch rises"
    );
    assert!(out.doppler_ratio[3] < 0.95, "receding source pitch drops");
    assert!((out.delay_secs[0] - (10.0 / 343.0)).abs() < 1e-5);

    // Speed-of-sound propagation delay: impulse at 3.43 m = 480 samples at 48 kHz.
    let mut delay = SpeedOfSoundDelay::new(48_000.0);
    let mut peak_idx = 0usize;
    let mut peak_val = 0.0_f32;
    for i in 0..600 {
        let inp = if i == 0 { 1.0 } else { 0.0 };
        let y = delay.process_sample(inp, 3.43, 343.0);
        if y.abs() > peak_val {
            peak_val = y.abs();
            peak_idx = i;
        }
    }
    assert!(
        (478..=482).contains(&peak_idx),
        "expected impulse arrival ~480 samples, got {peak_idx}"
    );

    // Air filter + occlusion cabin filter attenuate high-frequency content strongly.
    let mut air = Iso9613AirFilter::new(48_000.0);
    air.update_distance(120.0, cond);
    let mut occ = OcclusionCabinFilter::new(48_000.0);
    let mut hf_energy_out = 0.0_f32;
    for i in 0..1024 {
        let s = if i % 2 == 0 { 1.0 } else { -1.0 }; // Nyquist tone
        let y = occ.process_sample(air.process_sample(s), 0.9, 0.8);
        if i >= 512 {
            hf_energy_out += y * y;
        }
    }
    assert!(
        hf_energy_out < 1.0,
        "HF must be strongly damped: {hf_energy_out}"
    );

    // End-to-end zero-alloc binaural left-panned emitter favors left ear.
    let mut proc3d = Spatial3dProcessor::new(48_000.0);
    let pose_left = SpatialVoicePose {
        distance_m: 2.0,
        azimuth_rad: core::f32::consts::FRAC_PI_2,
        elevation_rad: 0.0,
        occlusion: 0.0,
        cabin_seal: 0.0,
    };
    let mut e_l = 0.0_f32;
    let mut e_r = 0.0_f32;
    {
        let _rt_guard = tonband::safety::RealTimeGuard::new();
        for i in 0..1024 {
            let s = libm::sinf(i as f32 * 0.25);
            let (l, r) = proc3d.process_sample(s, pose_left);
            if i >= 400 {
                e_l += l * l;
                e_r += r * r;
            }
        }
    }
    assert!(
        e_l > e_r * 1.4,
        "left-panned HRTF must favor left ear: L={e_l}, R={e_r}"
    );
}

#[test]
fn adaptive_stem_bus_quantizes_to_bar_and_mixes_with_simd() {
    // 48 kHz, 120 BPM, 4/4 -> 24_000 samples/beat, 96_000 samples/bar.
    let (mut bus, mut tx) = AdaptiveStemBus::<4, 8, 16>::with_channel(48_000.0, 120.0, 4, 16);
    bus.set_stem_gain_immediate(0, 1.0);
    bus.set_stem_gain_immediate(1, 0.0);
    assert!(bus.seed_param(0, 600.0));

    // Advance 12_000 samples (0.5 beat), queue bar-quantized transition to stem 1 + cutoff ramp.
    bus.advance_block(12_000, |_, _| {});
    tx.push(AdaptiveCommand::StemTransition(StemTransitionCommand {
        stem_index: 1,
        target_gain: 1.0,
        fade_samples: 0,
        quantize: QuantizeGrid::Bar,
        curve: RampCurve::EqualPower,
        state_id: 2,
    }))
    .expect("enqueue stem transition");
    tx.push(AdaptiveCommand::ParamRamp(ParamAutomationCommand {
        handle_id: 0,
        target_value: 2_400.0,
        ramp_samples: 4_800,
        quantize: QuantizeGrid::Beat,
        curve: RampCurve::Exponential,
    }))
    .expect("enqueue param ramp");

    // At 20_000 samples (before beat 1 = 24_000): neither has fired yet.
    let mut last_param = None;
    bus.advance_block(8_000, |id, v| {
        if id == 0 {
            last_param = Some(v);
        }
    });
    assert_eq!(bus.stem_gain(1), 0.0);
    assert_eq!(last_param, None);

    // Cross beat 1 (24_000) -> param ramp starts and finishes after 4_800 samples.
    bus.advance_block(4_800, |id, v| {
        if id == 0 {
            last_param = Some(v);
        }
    });
    assert!(last_param.is_some_and(|v| (v - 2_400.0).abs() < 1.0));
    assert_eq!(
        bus.stem_gain(1),
        0.0,
        "bar transition must wait until 96_000"
    );

    // Advance across bar 1 (96_000).
    bus.advance_block(72_000, |_, _| {});
    assert_eq!(bus.stem_gain(1), 1.0);
    assert_eq!(bus.active_state_id(), 2);

    // Verify SIMD stereo stem mixing.
    let s0 = [0.5_f32; 17];
    let s1 = [0.25_f32; 17];
    let mut out_l = [0.0_f32; 17];
    let mut out_r = [0.0_f32; 17];
    bus.mix_stereo_stems_simd(&[(&s0, &s0), (&s1, &s1)], &mut out_l, &mut out_r);
    for i in 0..17 {
        assert!((out_l[i] - 0.75).abs() < 1e-6);
        assert!((out_r[i] - 0.75).abs() < 1e-6);
    }
}

#[test]
fn hdr_loudness_window_and_perceptual_voice_stealing_virtualization() {
    let mut hdr = HdrLoudnessWindow::new(HdrWindowConfig::default());
    let mut alloc =
        PerceptualVoiceAllocator::<4>::new(2, 48_000.0, StealPolicy::QuietestPerceptual);

    let ambient = VoiceDescriptor {
        category: VoiceCategoryId(1),
        priority: 10.0,
        loudness_db: 52.0,
        distance_m: 8.0,
        category_cap: 0,
        is_player_focus: false,
        allow_virtualize: true,
    };
    let footstep = VoiceDescriptor {
        category: VoiceCategoryId(2),
        priority: 30.0,
        loudness_db: 60.0,
        distance_m: 1.0,
        category_cap: 1,
        is_player_focus: true,
        allow_virtualize: false,
    };
    let explosion = VoiceDescriptor {
        category: VoiceCategoryId(3),
        priority: 90.0,
        loudness_db: 108.0,
        distance_m: 3.0,
        category_cap: 0,
        is_player_focus: true,
        allow_virtualize: false,
    };

    let h_amb = match alloc.allocate(ambient, Some(&hdr)) {
        VoiceAllocOutcome::Active { handle, .. } => handle,
        other => panic!("expected active ambient, got {other:?}"),
    };
    let h_step = match alloc.allocate(footstep, Some(&hdr)) {
        VoiceAllocOutcome::Active { handle, .. } => handle,
        other => panic!("expected active footstep, got {other:?}"),
    };
    assert_eq!(alloc.active_count(), 2);

    // Budget is 2: loud explosion must steal the quieter ambient voice (not focused footstep).
    let (h_exp, stolen) = match alloc.allocate(explosion, Some(&hdr)) {
        VoiceAllocOutcome::Active { handle, stolen } => (handle, stolen),
        other => panic!("expected explosion steal, got {other:?}"),
    };
    assert_eq!(stolen, Some(h_amb));
    assert_eq!(alloc.lifecycle_of(h_amb), VoiceLifecycle::Free);
    assert_eq!(alloc.lifecycle_of(h_step), VoiceLifecycle::Active);

    // Tick so HDR window attacks upward toward the 108 dB explosion; quiet ambient is below floor.
    for _ in 0..8 {
        alloc.tick(512, 48_000.0, &mut hdr);
    }
    assert!(hdr.window_top_db() > 95.0);
    assert!(hdr.is_below_floor(ambient.loudness_db));
    assert_eq!(hdr.voice_gain_linear(ambient.loudness_db), 0.0);

    // New quiet ambient voice enters Virtual directly (0% DSP cost) and promotes once explosion stops.
    let h_amb2 = match alloc.allocate(ambient, Some(&hdr)) {
        VoiceAllocOutcome::Virtual { handle } => handle,
        other => panic!("expected virtualized ambient during explosion, got {other:?}"),
    };
    assert_eq!(alloc.virtual_count(), 1);
    assert!(alloc.release(h_exp));
    for _ in 0..250 {
        alloc.tick(512, 48_000.0, &mut hdr);
    }
    assert_eq!(alloc.lifecycle_of(h_amb2), VoiceLifecycle::Active);

    // Pair with LoudnessMeter calibration safely respecting true-peak ceiling.
    let mut meter = LoudnessMeter::new(48_000.0, 2);
    let tone = vec![0.1_f32; 1024];
    meter.push_interleaved(&tone);
    let measured = meter.integrated_lufs_f32().unwrap_or(-20.0);
    let gain = hdr.calibrate_from_lufs(measured, -2.0, 0.1);
    assert!(gain.is_finite() && gain > 0.0);
}

#[test]
fn sub_sample_delay_transparency_and_cached_hrtf_parity() {
    use tonband::game_audio::{BinauralHrtfDecoder, FoaEncoder, accumulate_ramped_simd};

    // 1. Sub-sample propagation delay (0.5 samples ≈ 0.00357 m at 48 kHz / 343 m/s) must never
    // read the oldest ring-buffer sample at `write_pos + 1`.
    let mut delay = SpeedOfSoundDelay::new(48_000.0);
    // Fill the entire 16,384-sample ring with a loud sentinel value (+0.95), then step to 0.0.
    for _ in 0..16_384 {
        let warmed = delay.process_sample(0.95, 0.0, 343.0);
        assert!(warmed.is_finite());
    }
    // Push two silent samples at d = 0.5 samples; stale ring entries must NOT bleed into output.
    let half_sample_m = 0.5 * 343.0 / 48_000.0;
    let y0 = delay.process_sample(0.0, half_sample_m, 343.0);
    let y1 = delay.process_sample(0.0, half_sample_m, 343.0);
    let y2 = delay.process_sample(0.0, half_sample_m, 343.0);
    assert!(
        y2.abs() < 1e-6,
        "stale ring sample leaked into sub-sample delay: y0={y0}, y1={y1}, y2={y2}"
    );

    // 2. Unoccluded filter and near-field air filter are transparent (zero HF coloration).
    let mut air = Iso9613AirFilter::new(48_000.0);
    air.update_distance(1.0, AtmosphereConditions::default());
    let mut occ = OcclusionCabinFilter::new(48_000.0);
    for i in 0..64 {
        let s = if i % 2 == 0 { 0.8_f32 } else { -0.8_f32 };
        let y = occ.process_sample(air.process_sample(s), 0.0, 0.0);
        assert!(
            (y - s).abs() < 1e-6,
            "near-field unoccluded path must be transparent: in={s}, out={y}"
        );
    }

    // 3. Cached `decode_mono_with_coeffs` matches full `FoaEncoder` -> `decode_sample`.
    let mut hrtf_ref = BinauralHrtfDecoder::new(48_000.0);
    let mut hrtf_fast = BinauralHrtfDecoder::new(48_000.0);
    let az = 0.72_f32;
    let el = 0.38_f32;
    let coeffs = hrtf_fast.compute_pan_coeffs(az, el);
    for i in 0..256 {
        let s = libm::sinf((i as f32 + 0.3) * 0.19) * 0.6;
        let foa = FoaEncoder::encode_mono(s, az, el);
        let (rl, rr) = hrtf_ref.decode_sample(foa);
        let (fl, fr) = hrtf_fast.decode_mono_with_coeffs(s, &coeffs);
        assert!((rl - fl).abs() < 1e-5, "L mismatch at {i}: {rl} vs {fl}");
        assert!((rr - fr).abs() < 1e-5, "R mismatch at {i}: {rr} vs {fr}");
    }

    // 4. Zero-alloc in-place `set_sample_rate` on `Spatial3dProcessor`.
    let mut proc3d = Spatial3dProcessor::new(48_000.0);
    {
        let _rt_guard = tonband::safety::RealTimeGuard::new();
        proc3d.set_sample_rate(44_100.0);
        let (l, r) = proc3d.process_sample(0.5, SpatialVoicePose::default());
        assert!(l.is_finite() && r.is_finite());
    }

    // 5. `accumulate_ramped_simd` ramps smoothly and continuously across samples.
    let src = [1.0_f32; 19];
    let mut dst = [0.0_f32; 19];
    accumulate_ramped_simd(&mut dst, &src, 0.2, 0.8);
    for (i, &val) in dst.iter().enumerate() {
        let expected = 0.2 + (0.6 / 19.0) * ((i + 1) as f32);
        assert!(
            (val - expected).abs() < 1e-6,
            "idx {i}: {val} vs {expected}"
        );
    }

    // 6. Smooth stem crossfade has no block-boundary staircase jump and fades last block cleanly.
    let mut bus = AdaptiveStemBus::<2, 4, 8>::new(48_000.0, 120.0, 4);
    bus.set_stem_gain_immediate(0, 1.0);
    bus.schedule_command(AdaptiveCommand::StemTransition(StemTransitionCommand {
        stem_index: 0,
        target_gain: 0.0,
        fade_samples: 512,
        quantize: QuantizeGrid::Immediate,
        curve: RampCurve::Linear,
        state_id: 1,
    }));
    let ones = [1.0_f32; 256];
    let mut out_l = [0.0_f32; 256];
    let mut out_r = [0.0_f32; 256];
    bus.advance_block(256, |_, _| {});
    bus.mix_stereo_stems_simd(&[(&ones, &ones)], &mut out_l, &mut out_r);
    assert!(out_l[0] > 0.99 && (out_l[255] - 0.5).abs() < 1e-5);
    bus.advance_block(256, |_, _| {});
    bus.mix_stereo_stems_simd(&[(&ones, &ones)], &mut out_l, &mut out_r);
    assert!((out_l[0] - (0.5 - 0.5 / 256.0)).abs() < 1e-5);
    assert!(out_l[255].abs() < 1e-5);

    // 7. HDR floor feathering avoids a hard cliff, and virtual promotion obeys category_cap.
    let hdr = HdrLoudnessWindow::new(HdrWindowConfig::default());
    let floor = hdr.window_floor_db();
    let just_above = hdr.voice_gain_linear(floor + 0.05);
    let mid_feather = hdr.voice_gain_linear(floor + 1.5);
    assert!(
        just_above > 0.0 && just_above < 0.005 && mid_feather > just_above,
        "expected smooth feather above HDR floor: just_above={just_above}, mid={mid_feather}"
    );
    let mut hdr_mut = HdrLoudnessWindow::new(HdrWindowConfig::default());
    hdr_mut.update(110.0, 0.25);
    let mut alloc =
        PerceptualVoiceAllocator::<4>::new(4, 48_000.0, StealPolicy::QuietestPerceptual);
    let capped = VoiceDescriptor {
        category: VoiceCategoryId(9),
        priority: 20.0,
        loudness_db: 50.0,
        distance_m: 2.0,
        category_cap: 1,
        is_player_focus: false,
        allow_virtualize: true,
    };
    assert!(matches!(
        alloc.allocate(capped, Some(&hdr_mut)),
        VoiceAllocOutcome::Virtual { .. }
    ));
    assert!(matches!(
        alloc.allocate(capped, Some(&hdr_mut)),
        VoiceAllocOutcome::Virtual { .. }
    ));
    assert_eq!(alloc.virtual_count(), 2);
    for _ in 0..300 {
        alloc.tick(512, 48_000.0, &mut hdr_mut);
    }
    assert_eq!(
        alloc.active_count(),
        1,
        "virtual promotion must respect category_cap=1"
    );
}

#[cfg(feature = "convolution-ir")]
#[test]
fn convolution_room_ir_swap_growth_is_smooth_and_dc_free() {
    use tonband::{
        buffer_pool::TEST_MUTEX,
        graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext, Transport},
        modules::convolution::{
            ConvolutionNode, ConvolutionSwapRequest, PartitionedIr, RoomIrSpec,
        },
    };

    let cabin = Arc::new(PartitionedIr::from_room_spec(RoomIrSpec::vehicle_cabin(
        48_000.0,
    )));
    let cathedral = Arc::new(PartitionedIr::from_room_spec(RoomIrSpec::stone_cathedral(
        48_000.0,
    )));

    // Verify all 4 room IR presets have negligible DC component (sum of DC FFT bins).
    for spec in [
        RoomIrSpec::vehicle_cabin(48_000.0),
        RoomIrSpec::urban_alley(48_000.0),
        RoomIrSpec::concrete_tunnel(48_000.0),
        RoomIrSpec::stone_cathedral(48_000.0),
    ] {
        let ir = PartitionedIr::from_room_spec(spec);
        let dc_sum: f32 = ir.partitions().iter().map(|p| p[0].re).sum();
        assert!(
            dc_sum.abs() < 0.05,
            "room IR DC sum should be near zero, got {dc_sum}"
        );
    }

    // Drive steady 220 Hz sine across a short -> long IR swap (cabin -> cathedral) and verify
    // zero click/step discontinuities across the ring-buffer growth + crossfade window.
    let _lock = TEST_MUTEX.lock();
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(256);
    pool.set_expansion_policy(false);
    let mut node = ConvolutionNode::new_with_partitioned_ir(cabin);
    let (swap_tx, retire_rx) = node.attach_ir_swap_channel(4);
    let transport = Transport {
        playing: true,
        bpm: 120.0,
        ..Default::default()
    };
    let ctx = ProcessContext {
        sample_rate: 48_000.0,
        channels: 2,
        transport: &transport,
        ..Default::default()
    };

    let omega = 2.0 * core::f32::consts::PI * 220.0 / 48_000.0;
    let mut prev = 0.0_f32;
    let mut max_step_during_swap = 0.0_f32;
    for blk in 0..56 {
        if blk == 34 {
            // Trigger after cabin's 14-partition history ring has wrapped (34*256 = 17 FFT blocks).
            swap_tx
                .push(ConvolutionSwapRequest::new(cathedral.clone()).with_crossfade_samples(2048))
                .expect("enqueue cathedral swap");
        }
        let mut audio = pool.get_audio_buffer_zeroed(256, 2);
        let raw = audio.as_raw_mut();
        for i in 0..256 {
            let s = libm::sinf(((blk * 256 + i) as f32) * omega) * 0.25;
            raw[i * 2] = s;
            raw[i * 2 + 1] = s;
        }
        let mut batch = pool.get_data_batch(2);
        batch.push(DataValue::Audio(audio));
        batch.push(DataValue::Control(1.0));
        let out_batch = {
            let _rt_guard = tonband::safety::RealTimeGuard::new();
            node.process_buffer(batch, 256, &mut pool, &ctx)
        };
        if let Some(DataValue::Audio(out_buf)) = out_batch.get(0) {
            let out_raw = out_buf.as_raw();
            for i in 0..256 {
                let s = out_raw[i * 2];
                assert!(s.is_finite());
                if blk >= 32 {
                    max_step_during_swap = max_step_during_swap.max((s - prev).abs());
                }
                prev = s;
            }
        }
        out_batch.return_to_pool(&mut pool);
    }
    assert!(
        max_step_during_swap < 0.04,
        "220 Hz sine swap must be click-free (max |Δs| = {max_step_during_swap})"
    );
    assert!(
        retire_rx.pop().is_some(),
        "expected outgoing cabin IR to be retired after crossfade completed"
    );
}
