//! ML.91 integration tests: universal engine `bypass: true`, exact `f64` `BiquadCoeffs`
//! low-frequency precision, sample-rate-invariant `ParameterSmoother` & `PerformanceFxNode`
//! timing, DSP edge-case hardening, zero-alloc RT `activate_impl`, and `EmbeddedModularGraph` API.
#![cfg(all(feature = "all_modules", feature = "std"))]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    f32::consts::FRAC_1_SQRT_2,
};

use tonband::{
    AudioBufferPool, AudioCommand, AudioThreadState, DataBatch, DataValue, GraphNode, NodeId,
    ProcessContext,
    commands::RenderWire,
    data_model::arranger::WarpMarker,
    dsp::biquad::{BiquadCoeffs, Df2tBiquadState},
    graph::{ExecutionUnit, GraphMessage, RecordMode, Transport},
    modules::{
        amplifier::AmplifierNode,
        audio_clip::AudioClipNode,
        audio_to_midi::AudioToMidiNode,
        bitcrusher::BitcrusherNode,
        chorus::ChorusNode,
        comb::CombNode,
        compressor::CompressorNode,
        cue_mix::CueMixNode,
        delay::DelayNode,
        disk_writer::DiskWriterNode,
        distortion::DistortionNode,
        dj_freeze::DjFreezeNode,
        dj_mixer::DjMixerNode,
        eq::EqNode,
        filter_selection::FilterSelectionNode,
        high_pass::{HighPassNode, LowPassNode},
        ladder_filter::LadderFilterNode,
        limiter::LimiterNode,
        mixer::MixerNode,
        mod_effect::ModEffectNode,
        modal_synth::ModalSynthNode,
        multiband_compressor::MultibandCompressorNode,
        net_dsp::NetworkDspNode,
        oscillator::OscillatorNode,
        performance_fx::PerformanceFxNode,
        phaser::PhaserNode,
        pitch_lock::PitchLockNode,
        pitch_shifter::PitchShifterNode,
        reverb::ReverbNode,
        stereo_imager::StereoImagerNode,
        synth::SynthNode,
        tape_effect::TapeEffectNode,
        vocoder::VocoderNode,
        wfs::WavefieldSynthesisNode,
    },
    queues::CommandReceiver,
};

struct CountingAllocator;

thread_local! {
    static COUNT_ALLOCS: Cell<bool> = const { Cell::new(false) };
    static THREAD_ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Delegates all allocation and deallocation directly to `std::alloc::System`
// while incrementing a thread-local counter when `COUNT_ALLOCS` is active.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if matches!(COUNT_ALLOCS.try_with(Cell::get), Ok(true)) {
            let _tracked = match THREAD_ALLOC_COUNT.try_with(|c| c.set(c.get().saturating_add(1))) {
                Ok(()) => true,
                Err(_teardown) => false,
            };
        }
        // SAFETY: Forwards exact `layout` to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Forwards exact `(ptr, layout)` allocated via `System` to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: CountingAllocator = CountingAllocator;

struct ResetGuard;

impl Drop for ResetGuard {
    fn drop(&mut self) {
        COUNT_ALLOCS.with(|c| c.set(false));
    }
}

fn measure_allocs<R>(f: impl FnOnce() -> R) -> (R, usize) {
    THREAD_ALLOC_COUNT.with(|c| c.set(0));
    COUNT_ALLOCS.with(|c| c.set(true));
    let _guard = ResetGuard;
    let out = f();
    let count = THREAD_ALLOC_COUNT.with(Cell::get);
    (out, count)
}

struct EmptyRx;

impl CommandReceiver for EmptyRx {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

const SR_8K: f32 = 8_000.0;
const SR_16K: f32 = 16_000.0;
const SR_44K1: f32 = 44_100.0;
const SR_48K: f32 = 48_000.0;
const SR_96K: f32 = 96_000.0;
const SR_192K: f32 = 192_000.0;
const STEREO_CHANNELS: usize = 2;
const BLOCK_FRAMES: usize = 128;

fn make_saw_source() -> OscillatorNode {
    let mut osc = OscillatorNode::default();
    osc.set_parameter("waveform", DataValue::Control(2.0));
    osc.set_parameter("freq", DataValue::Control(220.0));
    osc
}

fn render_blocks(state: &mut AudioThreadState, blocks: usize) -> Vec<f32> {
    let rx = EmptyRx;
    let mut out = vec![0.0_f32; blocks * BLOCK_FRAMES * STEREO_CHANNELS];
    for b in 0..blocks {
        let start = b * BLOCK_FRAMES * STEREO_CHANNELS;
        state.process(
            &mut out[start..start + BLOCK_FRAMES * STEREO_CHANNELS],
            None,
            &rx,
        );
    }
    out
}

fn render_dry_reference(blocks: usize) -> Vec<f32> {
    let mut state = AudioThreadState::new(STEREO_CHANNELS, f64::from(SR_48K));
    let src_id = NodeId::new();
    let src = make_saw_source();
    let src_def = src.definition();
    state.handle_command(AudioCommand::SpawnNode(src_id, Box::new(src)));
    state.handle_command(AudioCommand::UpdateTopology {
        wires: vec![],
        execution_order: vec![vec![ExecutionUnit::Node(src_id)]],
        definitions: vec![(src_id, src_def)],
        modulations: vec![],
    });
    state.handle_command(AudioCommand::SetMasterOutput(Some(src_id)));
    render_blocks(&mut state, blocks)
}

fn build_src_fx_engine(
    fx: Box<dyn GraphNode>,
    initial_bypass: bool,
    use_chain: bool,
) -> (AudioThreadState, NodeId) {
    let mut state = AudioThreadState::new(STEREO_CHANNELS, f64::from(SR_48K));
    let src_id = NodeId::new();
    let fx_id = NodeId::new();
    let src = make_saw_source();
    let src_def = src.definition();
    let fx_def = fx.definition();
    state.handle_command(AudioCommand::SpawnNode(src_id, Box::new(src)));
    state.handle_command(AudioCommand::SpawnNode(fx_id, fx));
    let exec_unit = if use_chain {
        vec![ExecutionUnit::Chain(vec![src_id, fx_id])]
    } else {
        vec![ExecutionUnit::Node(src_id), ExecutionUnit::Node(fx_id)]
    };
    state.handle_command(AudioCommand::UpdateTopology {
        wires: vec![RenderWire {
            source: src_id,
            source_port: 0,
            target: fx_id,
            target_port: 0,
            feedback: false,
        }],
        execution_order: vec![exec_unit],
        definitions: vec![(src_id, src_def), (fx_id, fx_def)],
        modulations: vec![],
    });
    state.handle_command(AudioCommand::SetMasterOutput(Some(fx_id)));
    if initial_bypass {
        state.handle_command(AudioCommand::SetNodeBypass(fx_id, true));
    }
    (state, fx_id)
}

fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(x, y)| (x - y).abs())
        .fold(0.0_f32, f32::max)
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

type FxNodeFactory = Box<dyn Fn() -> Box<dyn GraphNode>>;

fn with_params<N: GraphNode + 'static>(mut node: N, params: &[(&str, f32)]) -> Box<dyn GraphNode> {
    for &(name, val) in params {
        node.set_parameter(name, DataValue::Control(val));
    }
    Box::new(node)
}

fn build_fx_cases() -> Vec<(&'static str, FxNodeFactory)> {
    vec![
        (
            "LowPass(80Hz)",
            Box::new(|| with_params(LowPassNode::default(), &[("cutoff", 80.0)])),
        ),
        (
            "LadderFilter(80Hz)",
            Box::new(|| with_params(LadderFilterNode::default(), &[("cutoff", 80.0)])),
        ),
        (
            "HighPass(4kHz)",
            Box::new(|| with_params(HighPassNode::default(), &[("cutoff", 4_000.0)])),
        ),
        (
            "Reverb(mix=1.0)",
            Box::new(|| with_params(ReverbNode::default(), &[("mix", 1.0)])),
        ),
        (
            "Delay(mix=1.0)",
            Box::new(|| with_params(DelayNode::default(), &[("mix", 1.0), ("time", 0.25)])),
        ),
        (
            "Chorus(mix=1.0)",
            Box::new(|| with_params(ChorusNode::new(), &[("mix", 1.0), ("depth", 0.9)])),
        ),
        (
            "Distortion(drive=0.95)",
            Box::new(|| with_params(DistortionNode::default(), &[("drive", 0.95), ("mix", 1.0)])),
        ),
        (
            "Compressor(-36dB,20:1)",
            Box::new(|| {
                with_params(
                    CompressorNode::default(),
                    &[("thresh", -36.0), ("ratio", 20.0), ("attack", 0.1)],
                )
            }),
        ),
        (
            "Amplifier(gain=0.1)",
            Box::new(|| with_params(AmplifierNode::default(), &[("gain", 0.1)])),
        ),
        (
            "StereoImager(haas=4ms)",
            Box::new(|| with_params(StereoImagerNode::default(), &[("haas_ms", 4.0)])),
        ),
        (
            "Bitcrusher(bits=2)",
            Box::new(|| {
                with_params(
                    BitcrusherNode::default(),
                    &[("bits", 2.0), ("downsample", 16.0)],
                )
            }),
        ),
        (
            "Phaser(mix=1.0)",
            Box::new(|| with_params(PhaserNode::default(), &[("mix", 1.0), ("depth", 1.0)])),
        ),
        (
            "Eq(-18dB)",
            Box::new(|| {
                with_params(
                    EqNode::default(),
                    &[("low_gain", -18.0), ("high_gain", -18.0)],
                )
            }),
        ),
        (
            "TapeEffect(mix=1.0)",
            Box::new(|| with_params(TapeEffectNode::default(), &[("mix", 1.0), ("drive", 0.9)])),
        ),
        (
            "FilterSelection(80Hz)",
            Box::new(|| with_params(FilterSelectionNode::default(), &[("cutoff", 80.0)])),
        ),
        (
            "Comb(mix=1.0)",
            Box::new(|| with_params(CombNode::default(), &[("mix", 1.0), ("feedback", 0.8)])),
        ),
    ]
}

// ── 1. Universal SetNodeBypass across Node & Chain execution ────────────────

#[test]
fn test_universal_bypass_matches_dry_and_toggle_reenables_effect() {
    const TOTAL_BLOCKS: usize = 8;
    const STEADY_OFFSET: usize = 2 * BLOCK_FRAMES * STEREO_CHANNELS;
    let dry = render_dry_reference(TOTAL_BLOCKS);
    assert!(rms(&dry) > 0.2, "Expected audible saw reference");

    let rx = EmptyRx;
    for use_chain in [false, true] {
        let mode_label = if use_chain { "Chain" } else { "Node" };
        for (label, make_fx) in build_fx_cases() {
            // Sanity: wet effect genuinely alters the signal.
            let (mut wet_state, _) = build_src_fx_engine(make_fx(), false, use_chain);
            let wet_out = render_blocks(&mut wet_state, TOTAL_BLOCKS);
            let wet_diff = max_abs_diff(&dry[STEADY_OFFSET..], &wet_out[STEADY_OFFSET..]);
            assert!(
                wet_diff > 0.05,
                "[{mode_label}] {label}: wet must differ from dry (diff={wet_diff})"
            );

            // Initial `bypass: true`: exact dry output from frame 0, then toggle `false` -> wet,
            // then toggle `true` -> settles back to exact dry with 0 RT heap allocations.
            let (mut byp_state, fx_id) = build_src_fx_engine(make_fx(), true, use_chain);
            byp_state.pool.ensure_warm(32);
            let byp_out = render_blocks(&mut byp_state, 4);
            let init_diff = max_abs_diff(&dry[..byp_out.len()], &byp_out);
            assert!(
                init_diff < 1e-6,
                "[{mode_label}] {label}: initial bypass:true must match dry (diff={init_diff})"
            );

            // Toggle bypass -> false (re-enable effect) with 0 heap allocations.
            let ((), unbyp_allocs) = measure_allocs(|| {
                byp_state.handle_command(AudioCommand::SetNodeBypass(fx_id, false));
            });
            assert_eq!(
                unbyp_allocs, 0,
                "[{mode_label}] {label}: SetNodeBypass(false) allocated"
            );
            let reenabled = render_blocks(&mut byp_state, 4);
            let dry_tail = &dry[4 * BLOCK_FRAMES * STEREO_CHANNELS..];
            let reenabled_diff = max_abs_diff(
                &dry_tail[BLOCK_FRAMES * STEREO_CHANNELS..],
                &reenabled[BLOCK_FRAMES * STEREO_CHANNELS..],
            );
            assert!(
                reenabled_diff > 0.05,
                "[{mode_label}] {label}: SetNodeBypass(false) must re-enable wet FX (diff={reenabled_diff})"
            );

            // Re-toggle bypass -> true (live) with 0 heap allocations.
            let ((), rebyp_allocs) = measure_allocs(|| {
                byp_state.handle_command(AudioCommand::SetNodeBypass(fx_id, true));
            });
            assert_eq!(
                rebyp_allocs, 0,
                "[{mode_label}] {label}: SetNodeBypass(true) allocated"
            );
            let mut xfade_block = [0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
            let mut post_byp_block = [0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
            byp_state.process(&mut xfade_block, None, &rx);
            let ((), proc_allocs) = measure_allocs(|| {
                byp_state.process(&mut post_byp_block, None, &rx);
            });
            assert_eq!(
                proc_allocs, 0,
                "[{mode_label}] {label}: bypassed process() allocated"
            );
            let dry_ref_10 = render_dry_reference(10);
            let ref_slice = &dry_ref_10
                [9 * BLOCK_FRAMES * STEREO_CHANNELS..10 * BLOCK_FRAMES * STEREO_CHANNELS];
            let post_diff = max_abs_diff(ref_slice, &post_byp_block);
            assert!(
                post_diff < 1e-6,
                "[{mode_label}] {label}: settled live bypass must match dry (diff={post_diff})"
            );
        }
    }
}

#[test]
fn test_smoothed_internal_bypass_preserved_for_limiter_and_multiband() {
    const MB_PARAMS: &[(&str, f32)] = &[
        ("l_thresh", -36.0),
        ("m_thresh", -36.0),
        ("h_thresh", -36.0),
        ("l_ratio", 16.0),
        ("m_ratio", 16.0),
        ("h_ratio", 16.0),
    ];
    for use_chain in [false, true] {
        let mode = if use_chain { "Chain" } else { "Node" };
        let cases: [(&str, FxNodeFactory); 2] = [
            (
                "Limiter",
                Box::new(|| {
                    with_params(
                        LimiterNode::default(),
                        &[("ceiling", -12.0), ("oversample", 0.0)],
                    )
                }),
            ),
            (
                "MultibandCompressor",
                Box::new(|| with_params(MultibandCompressorNode::default(), MB_PARAMS)),
            ),
        ];
        for (label, make_fx) in cases {
            let dry_ref = render_dry_reference(50);
            let (mut state, fx_id) = build_src_fx_engine(make_fx(), true, use_chain);
            state.pool.ensure_warm(32);
            let dense = *state
                .node_id_to_dense
                .get(&fx_id)
                .expect("fx dense id exists");
            let lat_before = state.nodes[dense]
                .as_ref()
                .expect("node exists")
                .latency_samples();
            let lat_samples = (lat_before as usize) * STEREO_CHANNELS;

            // 1. Initial `bypass: true` from frame 0 matches PDC-delayed dry with 0 ramp leak.
            let init_buf = render_blocks(&mut state, 6);
            let cmp_len = init_buf.len() - lat_samples;
            let init_diff = max_abs_diff(&dry_ref[..cmp_len], &init_buf[lat_samples..]);
            assert!(
                init_diff < 1e-5,
                "[{mode}] {label}: initial bypass:true must match delayed dry from frame 0 (diff={init_diff})"
            );

            // 2. Toggle `bypass: false` -> active dynamics reduction with 0 RT heap allocations.
            let ((), unbyp_allocs) = measure_allocs(|| {
                state.handle_command(AudioCommand::SetNodeBypass(fx_id, false));
            });
            assert_eq!(unbyp_allocs, 0, "[{mode}] {label}: unbypass allocated");
            let wet_buf = render_blocks(&mut state, 8);
            let wet_tail = &wet_buf[4 * BLOCK_FRAMES * STEREO_CHANNELS..];
            let wet_peak = wet_tail
                .iter()
                .copied()
                .map(f32::abs)
                .fold(0.0_f32, f32::max);
            assert!(
                wet_peak < 0.45,
                "[{mode}] {label}: SetNodeBypass(false) must engage dynamics reduction (peak={wet_peak})"
            );

            // 3. Re-toggle `bypass: true` -> settles back to full-scale delayed dry, constant latency.
            let ((), rebyp_allocs) = measure_allocs(|| {
                state.handle_command(AudioCommand::SetNodeBypass(fx_id, true));
            });
            assert_eq!(rebyp_allocs, 0, "[{mode}] {label}: rebypass allocated");
            let rebyp_buf = render_blocks(&mut state, 32);
            let settled_start = 30 * BLOCK_FRAMES * STEREO_CHANNELS;
            let global_settled_start = 14 * BLOCK_FRAMES * STEREO_CHANNELS + settled_start;
            let settled_slice = &rebyp_buf[settled_start..];
            let dry_settled = &dry_ref[global_settled_start - lat_samples
                ..global_settled_start - lat_samples + settled_slice.len()];
            let settled_diff = max_abs_diff(dry_settled, settled_slice);
            assert!(
                settled_diff < 1e-5,
                "[{mode}] {label}: re-bypassed tail must match delayed dry (diff={settled_diff})"
            );
            let lat_after = state.nodes[dense]
                .as_ref()
                .expect("node exists")
                .latency_samples();
            assert_eq!(
                lat_before, lat_after,
                "[{mode}] {label}: latency must stay constant"
            );
        }
    }
}

// ── 2. Exact f64 BiquadCoeffs Low-Frequency Precision ───────────────────────

fn biquad_mag_db(c: &BiquadCoeffs, freq_hz: f64, sr_hz: f64) -> f64 {
    let omega = core::f64::consts::TAU * freq_hz / sr_hz;
    let (s1, c1) = (-omega).sin_cos();
    let (s2, c2) = (-2.0 * omega).sin_cos();
    let num_re = c.b0 + c.b1 * c1 + c.b2 * c2;
    let num_im = c.b1 * s1 + c.b2 * s2;
    let den_re = 1.0 + c.a1 * c1 + c.a2 * c2;
    let den_im = c.a1 * s1 + c.a2 * s2;
    let mag_sq = (num_re * num_re + num_im * num_im) / (den_re * den_re + den_im * den_im);
    (10.0 * mag_sq.log10()).max(-300.0)
}

fn measure_biquad_sine_db(c: &BiquadCoeffs, freq_hz: f64, sr: f32) -> f64 {
    let mut state = Df2tBiquadState::new();
    let sr_f64 = f64::from(sr);
    let total_samples = (sr_f64 * 1.5) as usize;
    let measure_samples = (sr_f64 * 0.25) as usize;
    let mut peak = 0.0_f64;
    for n in 0..total_samples {
        let x = (core::f64::consts::TAU * freq_hz * (n as f64) / sr_f64).sin() as f32;
        let y = state.process(x, c);
        assert!(y.is_finite(), "Non-finite biquad output at sample {n}");
        if n >= total_samples - measure_samples {
            peak = peak.max(f64::from(y.abs()));
        }
    }
    20.0 * peak.log10()
}

#[test]
fn test_biquad_lowpass_20hz_precision_44k1_to_192k() {
    for sr in [SR_44K1, SR_48K, SR_96K, SR_192K] {
        let bw = BiquadCoeffs::lowpass(sr, 20.0, FRAC_1_SQRT_2);
        let analytic_20 = biquad_mag_db(&bw, 20.0, f64::from(sr));
        assert!(
            (analytic_20 - (-3.0103)).abs() <= 0.05,
            "Butterworth 20 Hz @ {sr} Hz analytic gain = {analytic_20:.4} dB (expected -3.01 ± 0.05 dB)"
        );

        let time_20 = measure_biquad_sine_db(&bw, 20.0, sr);
        assert!(
            (time_20 - (-3.0103)).abs() <= 0.05,
            "Butterworth 20 Hz @ {sr} Hz time-domain gain = {time_20:.4} dB (expected -3.01 ± 0.05 dB)"
        );

        let mut max_passband_db = f64::NEG_INFINITY;
        for step in 1..=400 {
            let f = f64::from(step) * 0.5;
            max_passband_db = max_passband_db.max(biquad_mag_db(&bw, f, f64::from(sr)));
        }
        assert!(
            max_passband_db <= 0.02,
            "Butterworth 20 Hz @ {sr} Hz passband overshoot = {max_passband_db:.4} dB (> 0.02 dB)"
        );

        // Must also attenuate 80 Hz (~-24 dB), proving it did not collapse to passthrough.
        let stop_80 = biquad_mag_db(&bw, 80.0, f64::from(sr));
        assert!(
            stop_80 < -22.0,
            "Butterworth 20 Hz @ {sr} Hz failed to attenuate 80 Hz: {stop_80:.2} dB"
        );

        let res = BiquadCoeffs::lowpass(sr, 20.0, 4.0);
        let res_analytic_20 = biquad_mag_db(&res, 20.0, f64::from(sr));
        assert!(
            (res_analytic_20 - 12.0412).abs() <= 0.2,
            "Resonant Q=4 20 Hz @ {sr} Hz analytic peak = {res_analytic_20:.4} dB (expected +12.0 ± 0.2 dB)"
        );
        let res_time_20 = measure_biquad_sine_db(&res, 20.0, sr);
        assert!(
            (res_time_20 - 12.0412).abs() <= 0.2,
            "Resonant Q=4 20 Hz @ {sr} Hz time-domain peak = {res_time_20:.4} dB (expected +12.0 ± 0.2 dB)"
        );
    }
}

#[test]
fn test_biquad_highpass_bandpass_peaking_shelves_20hz_192k() {
    let hp = BiquadCoeffs::highpass(SR_192K, 20.0, FRAC_1_SQRT_2);
    let hp_20 = biquad_mag_db(&hp, 20.0, f64::from(SR_192K));
    let hp_1k = biquad_mag_db(&hp, 1_000.0, f64::from(SR_192K));
    assert!(
        (hp_20 - (-3.0103)).abs() <= 0.05,
        "Highpass 20 Hz @ 192 kHz = {hp_20:.4} dB"
    );
    assert!(
        hp_1k.abs() <= 0.02,
        "Highpass 1 kHz passband = {hp_1k:.4} dB"
    );

    let bp = BiquadCoeffs::bandpass(SR_192K, 20.0, 2.0);
    let bp_20 = biquad_mag_db(&bp, 20.0, f64::from(SR_192K));
    assert!(bp_20.abs() <= 0.05, "Bandpass 20 Hz peak = {bp_20:.4} dB");

    let pk_96 = BiquadCoeffs::peaking(SR_96K, 20.0, 2.0, 6.0);
    let pk_96_db = biquad_mag_db(&pk_96, 20.0, f64::from(SR_96K));
    assert!(
        (pk_96_db - 6.0).abs() <= 0.15,
        "Peaking +6 dB @ 20 Hz / 96 kHz = {pk_96_db:.4} dB"
    );
    let pk_192 = BiquadCoeffs::peaking(SR_192K, 20.0, 2.0, 6.0);
    let pk_192_db = biquad_mag_db(&pk_192, 20.0, f64::from(SR_192K));
    let pk_192_time = measure_biquad_sine_db(&pk_192, 20.0, SR_192K);
    assert!(
        (pk_192_db - 6.0).abs() <= 0.02,
        "Peaking +6 dB @ 20 Hz / 192 kHz = {pk_192_db:.4} dB"
    );
    assert!(
        (pk_192_time - 6.0).abs() <= 0.05,
        "Peaking +6 dB @ 20 Hz / 192 kHz time-domain = {pk_192_time:.4} dB"
    );

    let ls = BiquadCoeffs::low_shelf(SR_192K, 20.0, FRAC_1_SQRT_2, 6.0);
    let ls_2 = biquad_mag_db(&ls, 2.0, f64::from(SR_192K));
    let ls_1k = biquad_mag_db(&ls, 1_000.0, f64::from(SR_192K));
    assert!((ls_2 - 6.0).abs() <= 0.25, "Low shelf 2 Hz = {ls_2:.4} dB");
    assert!(ls_1k.abs() <= 0.05, "Low shelf 1 kHz = {ls_1k:.4} dB");

    let hs = BiquadCoeffs::high_shelf(SR_192K, 20.0, FRAC_1_SQRT_2, 6.0);
    let hs_1k = biquad_mag_db(&hs, 1_000.0, f64::from(SR_192K));
    assert!(
        (hs_1k - 6.0).abs() <= 0.1,
        "High shelf 1 kHz = {hs_1k:.4} dB"
    );

    let notch = BiquadCoeffs::notch(SR_192K, 20.0, 2.0);
    let notch_20 = biquad_mag_db(&notch, 20.0, f64::from(SR_192K));
    let notch_time_20 = measure_biquad_sine_db(&notch, 20.0, SR_192K);
    let notch_1k = biquad_mag_db(&notch, 1_000.0, f64::from(SR_192K));
    assert!(
        notch_20 < -60.0,
        "Notch 20 Hz @ 192 kHz analytic depth = {notch_20:.2} dB"
    );
    assert!(
        notch_time_20 < -60.0,
        "Notch 20 Hz @ 192 kHz time-domain depth = {notch_time_20:.2} dB"
    );
    assert!(notch_1k.abs() <= 0.02, "Notch 1 kHz = {notch_1k:.4} dB");

    let ap = BiquadCoeffs::allpass(SR_192K, 20.0, FRAC_1_SQRT_2);
    let ap_20 = biquad_mag_db(&ap, 20.0, f64::from(SR_192K));
    let ap_1k = biquad_mag_db(&ap, 1_000.0, f64::from(SR_192K));
    assert!(ap_20.abs() <= 0.05, "Allpass 20 Hz = {ap_20:.4} dB");
    assert!(ap_1k.abs() <= 0.02, "Allpass 1 kHz = {ap_1k:.4} dB");
}

// ── 3. Sample-Rate-Invariant ParameterSmoother & PerformanceFxNode ──────────

#[test]
fn test_smoothers_are_sample_rate_invariant_across_modules() {
    // SynthNode cutoff/resonance smoother updates alpha with sample rate.
    let mut synth_48 = SynthNode::new(8);
    let mut synth_96 = SynthNode::new(8);
    synth_48.activate(f64::from(SR_48K), BLOCK_FRAMES);
    synth_96.activate(f64::from(SR_96K), BLOCK_FRAMES);
    let ratio_synth = synth_48.cutoff_smoother.alpha / synth_96.cutoff_smoother.alpha;
    assert!(
        (ratio_synth - 2.0).abs() < 0.08,
        "SynthNode cutoff smoother must scale inversely with SR (48k={}, 96k={}, ratio={ratio_synth})",
        synth_48.cutoff_smoother.alpha,
        synth_96.cutoff_smoother.alpha
    );

    // DjMixerNode crossfader & master volume smoother scales with sample rate.
    let mut djm_48 = DjMixerNode::default();
    let mut djm_96 = DjMixerNode::default();
    djm_48.activate(f64::from(SR_48K), BLOCK_FRAMES);
    djm_96.activate(f64::from(SR_96K), BLOCK_FRAMES);
    let ratio_djm = djm_48.crossfader_smoother.alpha / djm_96.crossfader_smoother.alpha;
    assert!(
        (ratio_djm - 2.0).abs() < 0.08,
        "DjMixerNode crossfader smoother must scale with SR (ratio={ratio_djm})"
    );

    // MixerNode gain/master/vca smoothers scale with sample rate.
    let mut mix_48 = MixerNode::default();
    let mut mix_96 = MixerNode::default();
    mix_48.activate(f64::from(SR_48K), BLOCK_FRAMES);
    mix_96.activate(f64::from(SR_96K), BLOCK_FRAMES);
    let ratio_mix = mix_48.master_gain_smoother.alpha / mix_96.master_gain_smoother.alpha;
    assert!(
        (ratio_mix - 2.0).abs() < 0.08,
        "MixerNode master_gain_smoother must scale with SR (ratio={ratio_mix})"
    );

    // CueMixNode smoother reaches ~63.2% of step at t = tau (10 ms) at BOTH 48k and 96k.
    let mut cue_48 = CueMixNode::default();
    let mut cue_96 = CueMixNode::default();
    cue_48.activate(f64::from(SR_48K), BLOCK_FRAMES);
    cue_96.activate(f64::from(SR_96K), BLOCK_FRAMES);
    cue_48.smoother.set_immediate(0.0);
    cue_48.smoother.set_target(1.0);
    cue_96.smoother.set_immediate(0.0);
    cue_96.smoother.set_target(1.0);
    let v48 = cue_48.smoother.advance_n(480);
    let v96 = cue_96.smoother.advance_n(960);
    assert!(
        (v48 - v96).abs() < 0.005 && (v48 - 0.6321).abs() < 0.02,
        "CueMixNode 10ms smoother mismatch: 48k={v48:.4}, 96k={v96:.4}"
    );

    // PerformanceFxNode stutter capacity covers a full 1-beat (0.5 s = 48,000-frame) lookback at
    // 96 kHz / 120 BPM (whereas legacy hardcoded `44,100` stereo samples only held 22,050 frames!).
    // Write an impulse at frame 1,024 (block 1), follow with 46,080 frames of silence (blocks 2..46,
    // total lookback = 47,104 frames <= 48,000), then engage 1-beat stutter at block 47 and verify
    // the impulse from 47,104 frames earlier is still retained and replayed!
    let mut pfx = PerformanceFxNode::default();
    pfx.activate(f64::from(SR_96K), 1024);
    pfx.set_parameter("stutter_div", DataValue::Control(0.0));
    let mut pool = AudioBufferPool::new();
    let transport = Transport {
        bpm: 120.0,
        playing: true,
        ..Transport::default()
    };
    let ctx = ProcessContext {
        sample_rate: f64::from(SR_96K),
        transport: &transport,
        channels: STEREO_CHANNELS,
        delta_time: 1024.0 / SR_96K,
        ..ProcessContext::default()
    };
    let mut impulse_replayed = false;
    for block in 0..52 {
        let mut in_buf = pool.get_audio_buffer_zeroed(1024, STEREO_CHANNELS);
        if block == 1 {
            in_buf.as_raw_mut()[256 * STEREO_CHANNELS] = 0.9;
            in_buf.as_raw_mut()[256 * STEREO_CHANNELS + 1] = 0.9;
        }
        let stutter_gate = if block >= 47 { 1.0 } else { 0.0 };
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(stutter_gate),
        ]);
        let out = pfx.process_buffer(batch, 1024, &mut pool, &ctx);
        if block >= 47
            && let Some(DataValue::Audio(ob)) = out.get(0)
            && ob.as_raw().iter().any(|&s| s > 0.5)
        {
            impulse_replayed = true;
        }
        out.return_to_pool(&mut pool);
    }
    assert!(
        impulse_replayed,
        "PerformanceFxNode must repeat a full 1-beat (48,000-frame) stutter cycle at 96 kHz / 120 BPM"
    );
}

// ── 4. DSP Edge Cases & Zero-Alloc RT activate_impl ─────────────────────────

#[test]
fn test_vocoder_low_sample_rates_8k_and_16k_bounded_and_finite() {
    for sr in [SR_8K, SR_16K] {
        let mut voc = VocoderNode::default();
        voc.activate(f64::from(sr), BLOCK_FRAMES);
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(sr, STEREO_CHANNELS, 0);
        let mut energy = 0.0_f64;
        let mut peak = 0.0_f32;
        for b in 0..16 {
            let mut mod_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
            let mut car_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
            for i in 0..BLOCK_FRAMES {
                let t = ((b * BLOCK_FRAMES + i) as f32) / sr;
                let m = (core::f32::consts::TAU * 300.0 * t).sin() * 0.6;
                let c = (core::f32::consts::TAU * 220.0 * t).sin()
                    + 0.5 * (core::f32::consts::TAU * 1_200.0 * t).sin();
                for ch in 0..STEREO_CHANNELS {
                    mod_buf.as_raw_mut()[i * STEREO_CHANNELS + ch] = m;
                    car_buf.as_raw_mut()[i * STEREO_CHANNELS + ch] = c * 0.5;
                }
            }
            let batch = DataBatch::new(vec![
                DataValue::Audio(mod_buf),
                DataValue::Audio(car_buf),
                DataValue::Control(32.0),
                DataValue::Control(1.0),
            ]);
            let out = voc.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            let Some(DataValue::Audio(ob)) = out.get(0) else {
                panic!("Expected vocoder audio output");
            };
            for &s in ob.as_raw() {
                assert!(s.is_finite(), "Non-finite vocoder output at {sr} Hz");
                peak = peak.max(s.abs());
                energy += f64::from(s) * f64::from(s);
            }
            out.return_to_pool(&mut pool);
        }
        assert!(
            energy > 1e-3 && peak <= 1.05,
            "Vocoder at {sr} Hz must produce bounded audible output (energy={energy}, peak={peak})"
        );
    }
}

#[test]
fn test_audio_clip_duplicate_warp_markers_and_invalid_bpm_never_nan() {
    let mut pool = AudioBufferPool::new();
    let samples = std::sync::Arc::new(vec![0.5_f32; 48_000 * STEREO_CHANNELS]);
    let transport = Transport {
        bpm: 120.0,
        playing: true,
        position: 1.0,
        position_samples: 24_000,
        ..Transport::default()
    };
    let ctx = ProcessContext {
        sample_rate: f64::from(SR_48K),
        transport: &transport,
        channels: STEREO_CHANNELS,
        delta_time: BLOCK_FRAMES as f32 / SR_48K,
        ..ProcessContext::default()
    };

    for bad_bpm in [0.0_f32, -120.0, f32::NAN, f32::INFINITY, 120.0] {
        let mut clip = AudioClipNode {
            sample_data: Some(samples.clone()),
            channels: STEREO_CHANNELS,
            sample_rate: SR_48K,
            source_bpm: bad_bpm,
            target_bpm: 120.0,
            length_beats: 4.0,
            warp_markers: vec![
                WarpMarker {
                    beat_offset: 1.0,
                    sample_offset: 10_000,
                },
                WarpMarker {
                    beat_offset: 1.0,
                    sample_offset: 20_000,
                },
            ],
            ..AudioClipNode::default()
        };
        clip.activate(f64::from(SR_48K), BLOCK_FRAMES);
        let out = clip.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(ob)) = out.get(0) else {
            panic!("Expected audio output from AudioClipNode");
        };
        assert!(
            ob.as_raw().iter().all(|s| s.is_finite()),
            "AudioClipNode produced non-finite output for bpm={bad_bpm}"
        );
        assert!(
            clip.source_position.is_finite(),
            "AudioClipNode source_position became non-finite ({}) for bpm={bad_bpm}",
            clip.source_position
        );
        out.return_to_pool(&mut pool);
    }
}

#[test]
fn test_stereo_imager_30ms_haas_at_192k_and_smooth_enable() {
    let mut node = StereoImagerNode::default();
    node.activate(f64::from(SR_192K), 256);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(8);
    let ctx = ProcessContext::new(SR_192K, STEREO_CHANNELS, 0);

    // 30 ms @ 192 kHz = 5,760 samples (exceeds legacy 4,096-sample buffer!).
    // Inject a high-frequency burst in frame 0..8 and verify the Haas echo arrives around 5,760 samples,
    // NOT clamped at 4,095 samples!
    let mut energy_at_4095 = 0.0_f32;
    let mut energy_at_5760 = 0.0_f32;
    for block in 0..25 {
        let mut in_buf = pool.get_audio_buffer_zeroed(256, STEREO_CHANNELS);
        if block == 0 {
            for f in 0..8 {
                let val = if f % 2 == 0 { 0.8 } else { -0.8 };
                in_buf.as_raw_mut()[f * 2] = val;
                in_buf.as_raw_mut()[f * 2 + 1] = val;
            }
        }
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0),
            DataValue::Control(30.0), // full 30 ms Haas
            DataValue::Control(0.0),
        ]);
        let (out, allocs) = measure_allocs(|| node.process_buffer(batch, 256, &mut pool, &ctx));
        if block > 0 {
            assert_eq!(allocs, 0, "StereoImagerNode allocated at 192 kHz");
        }
        if let Some(DataValue::Audio(ob)) = out.get(0) {
            let raw = ob.as_raw();
            for f in 0..256 {
                let global_f = block * 256 + f;
                let side = (raw[f * 2 + 1] - raw[f * 2]).abs();
                if (4090..=4110).contains(&global_f) {
                    energy_at_4095 += side * side;
                }
                if (5758..=5772).contains(&global_f) {
                    energy_at_5760 += side * side;
                }
            }
        }
        out.return_to_pool(&mut pool);
    }
    assert!(
        energy_at_4095 < 1e-6 && energy_at_5760 > 0.05,
        "30 ms Haas @ 192 kHz must arrive at ~5760 samples, not 4095 (e4095={energy_at_4095}, e5760={energy_at_5760})"
    );

    // Enabling haas_ms (0 -> 15 ms) and crossing freq_width = 0.001 on a warm continuous sine must not click.
    let mut smooth_node = StereoImagerNode::default();
    smooth_node.activate(f64::from(SR_48K), BLOCK_FRAMES);
    let ctx_48 = ProcessContext::new(SR_48K, STEREO_CHANNELS, 0);
    let mut prev_l = 0.0_f32;
    let mut prev_r = 0.0_f32;
    let mut max_step = 0.0_f32;
    for block in 0..8 {
        let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
        for f in 0..BLOCK_FRAMES {
            let t = ((block * BLOCK_FRAMES + f) as f32) / SR_48K;
            let l = (core::f32::consts::TAU * 880.0 * t).sin() * 0.4;
            let r = (core::f32::consts::TAU * 660.0 * t).sin() * 0.4;
            in_buf.as_raw_mut()[f * 2] = l;
            in_buf.as_raw_mut()[f * 2 + 1] = r;
        }
        let target_haas = if block >= 3 { 15.0 } else { 0.0 };
        let target_fw = if block >= 5 { 0.8 } else { 0.0 };
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.2),
            DataValue::Control(target_haas),
            DataValue::Control(target_fw),
        ]);
        let out = smooth_node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx_48);
        if let Some(DataValue::Audio(ob)) = out.get(0) {
            let raw = ob.as_raw();
            for f in 0..BLOCK_FRAMES {
                let cl = raw[f * 2];
                let cr = raw[f * 2 + 1];
                if block >= 1 {
                    max_step = max_step.max((cl - prev_l).abs()).max((cr - prev_r).abs());
                }
                prev_l = cl;
                prev_r = cr;
            }
        }
        out.return_to_pool(&mut pool);
    }
    assert!(
        max_step < 0.25,
        "StereoImagerNode clicked across Haas / freq_width automation: max_step={max_step}"
    );
}

#[test]
fn test_disk_writer_preserves_pending_separator_when_full_and_sanitizes_nan() {
    let (prod, mut cons) = rtrb::RingBuffer::<f32>::new(8);
    let (bprod, _bcons) = rtrb::RingBuffer::<f32>::new(8);
    let mut writer = DiskWriterNode::new(prod, bprod);
    // At 120 BPM (2 beats/sec) & 48 kHz, 1 beat = 24,000 frames, so 4 frames = 4 / 24,000 beats.
    writer.handle_message(GraphMessage::SetRecordMode(RecordMode::LoopRecord {
        start: 0.0,
        end: 4.0 / 24_000.0,
    }));

    let mut pool = AudioBufferPool::new();
    let transport_take1 = Transport {
        playing: true,
        position_samples: 0,
        ..Transport::default()
    };
    let ctx1 = ProcessContext {
        sample_rate: f64::from(SR_48K),
        transport: &transport_take1,
        channels: STEREO_CHANNELS,
        ..ProcessContext::default()
    };

    // Take 1 fills all 8 slots (4 stereo frames) INCLUDING a stray NaN that MUST be sanitized to 0.0!
    let mut in1 = pool.get_audio_buffer_zeroed(4, STEREO_CHANNELS);
    in1.as_raw_mut()
        .copy_from_slice(&[0.25, f32::NAN, f32::INFINITY, -0.25, 0.5, 0.5, 0.75, 0.75]);
    let out1 = writer.process_buffer(
        DataBatch::new(vec![DataValue::Audio(in1), DataValue::Control(1.0)]),
        4,
        &mut pool,
        &ctx1,
    );
    out1.return_to_pool(&mut pool);
    assert!(
        writer.timing_state().loop_take_separator_pending,
        "Expected pending separator after sealing loop take 1"
    );

    // Take 2 arrives while ringbuffer has 0 free slots -> separator MUST stay pending!
    let mut in2 = pool.get_audio_buffer_zeroed(2, STEREO_CHANNELS);
    in2.as_raw_mut().fill(0.1);
    let out2 = writer.process_buffer(
        DataBatch::new(vec![DataValue::Audio(in2), DataValue::Control(1.0)]),
        2,
        &mut pool,
        &ctx1,
    );
    out2.return_to_pool(&mut pool);
    assert!(
        writer.timing_state().loop_take_separator_pending,
        "loop_take_separator_pending must NOT be cleared when ringbuffer is full"
    );

    // Drain take 1: ZERO NaN/Inf samples may appear inside audio payload!
    let mut drained1 = Vec::new();
    while let Ok(s) = cons.pop() {
        drained1.push(s);
    }
    assert_eq!(drained1.len(), 8);
    assert!(
        drained1.iter().all(|s| s.is_finite()),
        "Non-finite audio sample leaked into DiskWriter ringbuffer: {drained1:?}"
    );
    assert_eq!(drained1[1], 0.0);
    assert_eq!(drained1[2], 0.0);

    // Now ringbuffer has space: next block emits the 2-sample NaN separator followed by take samples!
    let mut in3 = pool.get_audio_buffer_zeroed(2, STEREO_CHANNELS);
    in3.as_raw_mut().fill(0.3);
    let out3 = writer.process_buffer(
        DataBatch::new(vec![DataValue::Audio(in3), DataValue::Control(1.0)]),
        2,
        &mut pool,
        &ctx1,
    );
    out3.return_to_pool(&mut pool);
    assert!(!writer.timing_state().loop_take_separator_pending);
    let s0 = cons.pop().expect("sep ch0");
    let s1 = cons.pop().expect("sep ch1");
    let s2 = cons.pop().expect("take ch0");
    assert!(s0.is_nan() && s1.is_nan(), "Expected NaN separator frame");
    assert!((s2 - 0.3).abs() < 1e-6);
}

#[test]
fn test_zero_heap_allocations_in_process_after_activate() {
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(64);

    for sr in [SR_96K, SR_192K] {
        let ctx = ProcessContext::new(sr, STEREO_CHANNELS, 0);
        let mut nodes: Vec<(&str, Box<dyn GraphNode>)> = vec![
            ("CombNode", Box::new(CombNode::default())),
            ("ModEffectNode", Box::new(ModEffectNode::default())),
            ("PitchShifterNode", Box::new(PitchShifterNode::default())),
            ("PitchLockNode", Box::new(PitchLockNode::default())),
            ("AudioToMidiNode", Box::new(AudioToMidiNode::default())),
            ("DjFreezeNode", {
                let mut djf = DjFreezeNode::default();
                djf.set_parameter("freeze", DataValue::Control(1.0));
                Box::new(djf)
            }),
            (
                "WavefieldSynthesisNode",
                Box::new(WavefieldSynthesisNode::default()),
            ),
            ("NetworkDspNode", {
                let peer = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind loopback UDP");
                let addr = peer.local_addr().expect("loopback local_addr");
                Box::new(NetworkDspNode::new(addr.to_string()))
            }),
            ("ModalSynthNode", Box::new(ModalSynthNode::default())),
        ];

        for (name, node) in &mut nodes {
            node.activate(f64::from(sr), BLOCK_FRAMES);
            let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
            for i in 0..BLOCK_FRAMES {
                let s = (core::f32::consts::TAU * 440.0 * (i as f32) / sr).sin() * 0.5;
                in_buf.as_raw_mut()[i * 2] = s;
                in_buf.as_raw_mut()[i * 2 + 1] = s;
            }
            let mut batch = pool.get_data_batch(4);
            batch.push(DataValue::Audio(in_buf));
            let (out, allocs) =
                measure_allocs(|| node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx));
            assert_eq!(
                allocs, 0,
                "{name}::process_buffer allocated {allocs} time(s) on first block after activate({sr} Hz)"
            );
            out.return_to_pool(&mut pool);
        }
    }
}

// ── 5. EmbeddedModularGraph Public API & Full-Queue Backpressure ────────────

#[test]
fn test_embedded_modular_graph_param_index_catalog_and_queue_full_backpressure() {
    use tonband::EmbeddedModularGraph;

    let mut graph = EmbeddedModularGraph::new(SR_48K);

    // Typed catalog APIs.
    let summaries = graph.module_summaries();
    assert!(
        summaries.len() >= 20,
        "Expected populated module summaries, got {}",
        summaries.len()
    );
    assert!(summaries.iter().any(|s| s.name == "LowPass"));

    let lp_desc = graph
        .module_descriptor("LowPass")
        .expect("LowPass descriptor must resolve");
    assert_eq!(lp_desc.name, "LowPass");
    assert_ne!(lp_desc.parameters.len(), 0);
    assert!(graph.module_descriptor("").is_none());
    assert!(graph.module_descriptor("NonExistentModuleXyz").is_none());

    // Idiomatic `param_index` matches `resolve_param_index` and supports `bypass`.
    let osc_node_id: u32 = 1;
    let lpf_node_id: u32 = 2;
    assert!(
        graph
            .spawn_node(osc_node_id, "Oscillator")
            .expect("spawn osc")
    );
    assert!(graph.spawn_node(lpf_node_id, "LowPass").expect("spawn lpf"));
    assert!(
        graph
            .connect_nodes(osc_node_id, "out", lpf_node_id, "in")
            .expect("connect osc -> lpf")
    );
    assert!(graph.set_master_output(lpf_node_id));

    let cutoff_idx = graph
        .param_index(lpf_node_id, "cutoff")
        .expect("cutoff param_index");
    assert_eq!(
        cutoff_idx as i32,
        graph.resolve_param_index(lpf_node_id, "cutoff")
    );
    let bypass_idx = graph
        .param_index(lpf_node_id, "bypass")
        .expect("bypass param_index");
    assert!(graph.param_index(lpf_node_id, "no_such_param").is_none());
    assert!(graph.param_index(999, "cutoff").is_none());

    assert!(graph.set_node_parameter_fast(lpf_node_id, cutoff_idx, 80.0));
    assert!(graph.set_node_parameter_fast(lpf_node_id, bypass_idx, 1.0));
    let mut left_byp = [0.0_f32; BLOCK_FRAMES];
    let mut right_byp = [0.0_f32; BLOCK_FRAMES];
    assert_eq!(
        graph.render_planar_block(&mut left_byp, &mut right_byp),
        BLOCK_FRAMES
    );
    assert!(
        rms(&left_byp) > 0.1,
        "EmbeddedModularGraph bypassed LowPass(80Hz) must pass signal"
    );

    // Detach audio thread and saturate CommandQueue -> `set_node_parameter_fast` MUST return `false`.
    let (mut rt_state, cmd_queue) = graph
        .detach_audio_thread()
        .expect("detach audio thread once");
    assert!(graph.detach_audio_thread().is_none());

    let mut accepted = 0_usize;
    let mut rejected = false;
    for step in 0..8_192 {
        let freq = 100.0 + (step as f32);
        if graph.set_node_parameter_fast(lpf_node_id, cutoff_idx, freq) {
            accepted += 1;
        } else {
            rejected = true;
            break;
        }
    }
    assert!(
        accepted > 0 && rejected,
        "set_node_parameter_fast must return false when command_queue is full (accepted={accepted})"
    );

    // Drain queued commands into the detached RT state and confirm `set_node_parameter_fast` succeeds again.
    rt_state.realtime_safety_checks = false;
    let drained = rt_state.process_incoming_commands(&cmd_queue);
    assert!(!drained);
    assert!(
        graph.set_node_parameter_fast(lpf_node_id, cutoff_idx, 1_200.0),
        "set_node_parameter_fast must succeed again after command_queue drains"
    );
}
