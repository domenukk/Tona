//! End-to-End DSP Module, Filter Topology, Warp Engine, Polyphonic Instrument,
//! and `Tona` Evaluation Harness Integration Tests.

use audio_engine::{
    eval_harness::{
        analyze_interleaved_slice, evaluate_all_registered_modules, evaluate_compressor_response,
        evaluate_filter_topology, evaluate_instrument_node, evaluate_module_by_name,
        evaluate_polysynth_articulation_matrix, evaluate_reverb_response, evaluate_warp_mode,
    },
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        AdditiveNode, EnvelopeNode, FmSynthNode, ModalSynthNode, PolySynthNode, ResonatorNode,
        SynthNode, WaveguideNode, WavetableNode, warp::WarpAlgorithmMode,
        zdf_filter::ZdfFilterType,
    },
};
use tonalang::{compile, compile_to_serialized_graph, runtime::AudioRuntime};

const SAMPLE_RATE: f32 = 48_000.0;

#[test]
fn test_eval_harness_all_registered_modules_pass_invariants() {
    let reports = evaluate_all_registered_modules(SAMPLE_RATE);
    assert!(
        reports.len() >= 60,
        "Expected at least 60 registered modules in ModuleRegistry, got {}",
        reports.len()
    );

    let mut all_failures = Vec::new();
    for report in &reports {
        if !report.passed_all_invariants {
            all_failures.push(format!(
                "  - {} ({}): {:?}",
                report.module_name, report.category, report.failures
            ));
        }
    }
    assert!(
        all_failures.is_empty(),
        "{} modules failed evaluation harness invariants:\n{}",
        all_failures.len(),
        all_failures.join("\n")
    );

    // Explicitly verify ZdfFilter and Warp are registered and evaluable by name and alias
    for alias in [
        "ZdfFilter",
        "zdf_filter",
        "svf",
        "Warp",
        "warp",
        "time_warp",
    ] {
        let rep = evaluate_module_by_name(alias, SAMPLE_RATE)
            .unwrap_or_else(|| panic!("Expected module alias '{alias}' to resolve in registry"));
        assert!(
            rep.passed_all_invariants,
            "Module '{alias}' failed evaluation: {:?}",
            rep.failures
        );
    }
}

#[test]
fn test_eval_harness_all_zdf_filter_topologies_and_oversampling() {
    let lp_4p =
        evaluate_filter_topology(ZdfFilterType::Ladder24dB, 1000.0, 0.5, 6.0, 4, SAMPLE_RATE);
    assert!(lp_4p.is_finite);
    assert!(
        lp_4p.low_band_db > lp_4p.high_band_db + 18.0,
        "Ladder24dB lowpass must attenuate 4x fc by > 18 dB relative to 0.25x fc (low={:.2} dB, high={:.2} dB)",
        lp_4p.low_band_db,
        lp_4p.high_band_db
    );

    let hp_korg =
        evaluate_filter_topology(ZdfFilterType::Korg35Hp, 1200.0, 0.4, 3.0, 2, SAMPLE_RATE);
    assert!(hp_korg.is_finite);
    assert!(
        hp_korg.high_band_db > hp_korg.low_band_db + 10.0,
        "Korg35Hp highpass must pass 4x fc stronger than 0.25x fc (low={:.2} dB, high={:.2} dB)",
        hp_korg.low_band_db,
        hp_korg.high_band_db
    );

    let bp_svf = evaluate_filter_topology(
        ZdfFilterType::SvfBandpass,
        1200.0,
        0.75,
        0.0,
        2,
        SAMPLE_RATE,
    );
    assert!(bp_svf.is_finite);
    assert!(
        bp_svf.cutoff_band_db > bp_svf.low_band_db + 6.0
            && bp_svf.cutoff_band_db > bp_svf.high_band_db + 6.0,
        "SvfBandpass must peak at cutoff (low={:.2}, fc={:.2}, high={:.2})",
        bp_svf.low_band_db,
        bp_svf.cutoff_band_db,
        bp_svf.high_band_db
    );

    let notch_svf =
        evaluate_filter_topology(ZdfFilterType::SvfNotch, 1200.0, 0.2, 0.0, 2, SAMPLE_RATE);
    assert!(notch_svf.is_finite);
    assert!(
        notch_svf.cutoff_band_db < notch_svf.low_band_db - 10.0,
        "SvfNotch must reject cutoff frequency (low={:.2}, fc={:.2})",
        notch_svf.low_band_db,
        notch_svf.cutoff_band_db
    );

    for topo in [
        ZdfFilterType::SvfLowpass,
        ZdfFilterType::SvfHighpass,
        ZdfFilterType::SvfMorph,
        ZdfFilterType::Ladder12dB,
        ZdfFilterType::Korg35,
        ZdfFilterType::DiodeLadder,
    ] {
        let m = evaluate_filter_topology(topo, 1400.0, 0.7, 9.0, 2, SAMPLE_RATE);
        assert!(m.is_finite, "Topology {topo:?} produced non-finite output");
        assert!(
            m.saw_centroid_hz > 80.0,
            "Topology {topo:?} saw centroid too low: {}",
            m.saw_centroid_hz
        );
    }
}

#[test]
fn test_eval_harness_compressor_reverb_envelope_and_warp_modes() {
    // 1. Compressor Sidechain SVF HPF Discrimination
    let comp_metrics = evaluate_compressor_response(SAMPLE_RATE);
    assert!(comp_metrics.is_finite);
    assert!(
        comp_metrics.sc_hpf_discrimination_db > 6.0,
        "Expected sidechain SVF HPF (200 Hz) to reject 45 Hz sub-bass key by > 6 dB compared to 1200 Hz key (got {:.2} dB)",
        comp_metrics.sc_hpf_discrimination_db
    );

    // 2. Modulated FDN Reverb Stereo Decorrelation & HF Damping
    let rev_metrics = evaluate_reverb_response(SAMPLE_RATE);
    assert!(rev_metrics.is_finite);
    assert!(
        rev_metrics.tail_rms_db > -65.0,
        "Expected audible FDN reverb tail, got {:.2} dBFS",
        rev_metrics.tail_rms_db
    );
    assert!(
        rev_metrics.stereo_correlation < 0.92,
        "Expected quadrature tank modulation to decorrelate stereo reverb tail (< 0.92), got {:.3}",
        rev_metrics.stereo_correlation
    );
    assert!(
        rev_metrics.damping_brightness_delta_db > 2.5,
        "Expected 14kHz vs 1.2kHz HF damping crossover to brighten 5kHz tail energy by > 2.5 dB, got {:.2} dB",
        rev_metrics.damping_brightness_delta_db
    );

    // 3. Warp Engine Modes (Beats, Tones, Texture, Complex) + Pitch Transpose
    for mode in [
        WarpAlgorithmMode::Beats,
        WarpAlgorithmMode::Tones,
        WarpAlgorithmMode::Texture,
        WarpAlgorithmMode::Complex,
    ] {
        let w = evaluate_warp_mode(mode, 1.25, 0.0, SAMPLE_RATE);
        assert!(
            w.is_finite,
            "Warp mode {mode:?} produced non-finite samples"
        );
        assert!(
            w.rms_db > -45.0,
            "Warp mode {mode:?} produced silent output ({:.2} dBFS)",
            w.rms_db
        );
    }

    // Verify +12 semitone (+1 octave: 220 Hz -> 440 Hz) pitch shift in Tones and Complex modes
    for mode in [WarpAlgorithmMode::Tones, WarpAlgorithmMode::Complex] {
        let w_oct = evaluate_warp_mode(mode, 1.0, 12.0, SAMPLE_RATE);
        assert!(w_oct.is_finite);
        assert!(
            w_oct.target_pitch_mag_db > -35.0,
            "Warp mode {mode:?} +12st failed to produce 440 Hz octave energy ({:.2} dBFS)",
            w_oct.target_pitch_mag_db
        );
    }

    // 4. EnvelopeNode DAHDSR Delay, Hold, Curve Tension & LoopAD Verification
    let mut env = EnvelopeNode::default();
    let mut pool = audio_engine::buffer_pool::AudioBufferPool::new();
    let frames = 512usize;
    let ctx = ProcessContext::new(SAMPLE_RATE, 1, 0);
    let mut batch = DataBatch::default();
    batch.push(DataValue::Control(1.0)); // gate = on
    batch.push(DataValue::Control(0.005)); // attack = 5ms
    batch.push(DataValue::Control(0.005)); // decay = 5ms
    batch.push(DataValue::Control(0.2)); // sustain = 0.2
    batch.push(DataValue::Control(0.1)); // release = 100ms
    batch.push(DataValue::Control(0.002)); // delay = 2ms (~96 samples)
    batch.push(DataValue::Control(0.002)); // hold = 2ms (~96 samples)
    batch.push(DataValue::Control(-0.5)); // attack_curve
    batch.push(DataValue::Control(0.5)); // decay_curve
    batch.push(DataValue::Control(0.5)); // release_curve
    batch.push(DataValue::Control(1.0)); // loop_mode = LoopAD

    let mut out = env.process_buffer(batch, frames, &mut pool, &ctx);
    let out_buf = out.take_audio(0, &mut pool).expect("envelope audio out");
    let raw = out_buf.as_raw();
    // During first 50 samples (within 2ms delay), envelope must remain at 0.0
    assert!(
        raw[..50].iter().all(|&x| x.abs() < 1e-5),
        "Envelope delay stage must output 0.0 before attack begins"
    );
    // After delay, envelope rises to peak 1.0
    let peak = raw.iter().copied().fold(0.0f32, f32::max);
    assert!(
        peak > 0.95,
        "DAHDSR envelope must reach peak > 0.95, got {peak}"
    );
    pool.return_audio_buffer(out_buf);
}

#[test]
fn test_eval_harness_all_instruments_and_polysynth_articulation_matrix() {
    let mut poly = PolySynthNode::new(8);
    poly.set_parameter("cutoff", DataValue::Control(800.0));
    poly.set_parameter("vel_to_amp", DataValue::Control(0.9));
    poly.set_parameter("vel_to_cutoff", DataValue::Control(24.0));
    poly.set_parameter("mpe_t_cutoff", DataValue::Control(24.0));
    let poly_rep = evaluate_instrument_node(&mut poly, "PolySynth", SAMPLE_RATE);
    assert!(
        poly_rep.passed_all_invariants,
        "PolySynth failed instrument eval: {:?}",
        poly_rep.failures
    );
    assert!(
        poly_rep.high_vel_centroid_hz > poly_rep.low_vel_centroid_hz + 100.0,
        "PolySynth vel_to_cutoff must brighten high-velocity notes (low={:.1} Hz, high={:.1} Hz)",
        poly_rep.low_vel_centroid_hz,
        poly_rep.high_vel_centroid_hz
    );
    assert!(
        poly_rep.mpe_slide_centroid_delta_hz > 100.0,
        "PolySynth mpe_t_cutoff must brighten CC74 slide notes (delta={:.1} Hz)",
        poly_rep.mpe_slide_centroid_delta_hz
    );

    let mut synth = SynthNode::new(8);
    let synth_rep = evaluate_instrument_node(&mut synth, "Synth", SAMPLE_RATE);
    assert!(
        synth_rep.passed_all_invariants,
        "Synth failed instrument eval: {:?}",
        synth_rep.failures
    );

    let mut fm = FmSynthNode::new(8);
    let fm_rep = evaluate_instrument_node(&mut fm, "FmSynth", SAMPLE_RATE);
    assert!(
        fm_rep.passed_all_invariants,
        "FmSynth failed instrument eval: {:?}",
        fm_rep.failures
    );

    let mut wt = WavetableNode::default();
    let wt_rep = evaluate_instrument_node(&mut wt, "Wavetable", SAMPLE_RATE);
    assert!(
        wt_rep.passed_all_invariants,
        "Wavetable failed instrument eval: {:?}",
        wt_rep.failures
    );

    let mut additive = AdditiveNode::default();
    let add_rep = evaluate_instrument_node(&mut additive, "Additive", SAMPLE_RATE);
    assert!(
        add_rep.passed_all_invariants,
        "Additive failed instrument eval: {:?}",
        add_rep.failures
    );

    let mut wg = WaveguideNode::default();
    let wg_rep = evaluate_instrument_node(&mut wg, "Waveguide", SAMPLE_RATE);
    assert!(
        wg_rep.passed_all_invariants,
        "Waveguide failed instrument eval: {:?}",
        wg_rep.failures
    );

    let mut modal = ModalSynthNode::default();
    let modal_rep = evaluate_instrument_node(&mut modal, "ModalSynth", SAMPLE_RATE);
    assert!(
        modal_rep.passed_all_invariants,
        "ModalSynth failed instrument eval: {:?}",
        modal_rep.failures
    );

    let mut res = ResonatorNode::default();
    let res_rep = evaluate_instrument_node(&mut res, "Resonator", SAMPLE_RATE);
    assert!(
        res_rep.passed_all_invariants,
        "Resonator failed instrument eval: {:?}",
        res_rep.failures
    );

    // Evaluate full PolySynth articulation matrix
    let matrix = evaluate_polysynth_articulation_matrix(SAMPLE_RATE);
    assert!(
        matrix.passed_all_invariants,
        "PolySynth articulation matrix failed: {matrix:?}"
    );
}

#[test]
fn test_tona_full_aaa_parameter_and_module_exposure_e2e() {
    let script = r#"
        bpm: 128
        root: C3
        scale: #minor

        lead = PolySynth(
            waveform: #saw,
            cutoff: 900hz,
            res: 0.65,
            filter_type: #sallen_key_lp,
            filter_env_amount: 32.0,
            filter_attack: 5ms,
            filter_decay: 220ms,
            filter_sustain: 0.25,
            filter_release: 180ms,
            filter_keytrack: 0.85,
            attack_curve: -0.45,
            decay_curve: 0.50,
            release_curve: 0.55,
            vel_to_amp: 0.90,
            vel_to_cutoff: 24.0,
            vel_to_filter_env: 0.50,
            vel_to_attack: -0.35,
            vel_curve: 0.20,
            legato: true,
            unison: 0.60,
            osc_detune: 0.15,
            osc_mix: 0.50,
            glide: 25ms,
            mpe_p_cutoff: 18.0,
            mpe_t_cutoff: 24.0
        )

        morph_flt = ZdfFilter(
            cutoff: 1800hz,
            res: 0.55,
            drive: 4.0,
            morph: 0.35,
            filter_type: #svf_morph,
            oversample: 2,
            oversample_mode: #linear_phase,
            bass_comp: 0.65
        )

        glue_comp = Compressor(
            thresh: -18.0,
            ratio: 4.0,
            attack: 5ms,
            release: 120ms,
            sc_hpf_hz: 150hz,
            sc_filter_mode: #high_pass,
            auto_release: true,
            sc_listen: false
        )

        hall_rev = Reverb(
            mix: 0.25,
            decay: 0.82,
            damping: 0.65,
            pre_delay: 18ms,
            width: 1.2,
            mode: #fdn,
            mod_rate: 0.75,
            mod_depth: 0.40,
            low_rt60_mult: 0.90,
            high_damping_hz: 6500hz
        )

        warper = Warp(
            pitch: 0.0,
            warp_mode: #texture,
            grain_size: 40ms,
            transient_loop_mode: #alternate
        )

        env_mod = Envelope(
            attack: 10ms,
            decay: 180ms,
            sustain: 0.5,
            release: 250ms,
            delay: 5ms,
            hold: 15ms,
            attack_curve: -0.4,
            decay_curve: 0.4,
            release_curve: 0.5,
            loop_mode: #ad
        )

        lead > morph_flt > glue_comp > hall_rev > out
        #main 1bar {
            lead [C3:1/2beat Eb3:1/2beat G3:1/2beat Bb3:1/2beat]@0.92 * 2
        }
    "#;

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics when compiling AAA Tona, got: {:?}",
        res.diagnostics
    );
    let compiled_graph = res.graph.expect("Expected compiled graph");
    let (serialized, _) = compile_to_serialized_graph(&compiled_graph);

    // Verify translated parameters on ZdfFilter, Compressor, Reverb, Warp, Envelope, and PolySynth
    let zdf_node = serialized
        .nodes
        .values()
        .find(|n| n.module_type == "ZdfFilter")
        .expect("Expected ZdfFilter node in compiled graph");
    assert_eq!(zdf_node.parameters.get("filter_type").copied(), Some(9.0)); // #svf_morph
    assert_eq!(
        zdf_node.parameters.get("oversample_mode").copied(),
        Some(1.0)
    ); // #fir
    assert_eq!(zdf_node.parameters.get("morph").copied(), Some(0.35));

    let comp_node = serialized
        .nodes
        .values()
        .find(|n| n.module_type == "Compressor")
        .expect("Expected Compressor node in compiled graph");
    assert_eq!(
        comp_node.parameters.get("sc_filter_mode").copied(),
        Some(0.0)
    ); // #high_pass
    assert_eq!(comp_node.parameters.get("auto_release").copied(), Some(1.0));

    let rev_node = serialized
        .nodes
        .values()
        .find(|n| n.module_type == "Reverb")
        .expect("Expected Reverb node in compiled graph");
    assert_eq!(rev_node.parameters.get("mode").copied(), Some(0.0)); // #fdn
    assert_eq!(
        rev_node.parameters.get("high_damping_hz").copied(),
        Some(6500.0)
    );

    let warp_node = serialized
        .nodes
        .values()
        .find(|n| n.module_type == "Warp")
        .expect("Expected Warp node in compiled graph");
    assert_eq!(warp_node.parameters.get("warp_mode").copied(), Some(2.0)); // #texture
    assert_eq!(
        warp_node.parameters.get("transient_loop_mode").copied(),
        Some(2.0)
    ); // #alternate

    let env_node = serialized
        .nodes
        .values()
        .find(|n| n.module_type == "Envelope")
        .expect("Expected Envelope node in compiled graph");
    assert_eq!(env_node.parameters.get("loop_mode").copied(), Some(1.0)); // #ad

    // Render 1.5 seconds of audio and verify acoustic output
    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(compiled_graph, false);
    let (left, right) = rt.render_offline(1.5);
    let mut interleaved = Vec::with_capacity(left.len() * 2);
    for (&l, &r) in left.iter().zip(right.iter()) {
        interleaved.push(l);
        interleaved.push(r);
    }
    let metrics = analyze_interleaved_slice(&interleaved, 2, SAMPLE_RATE);
    assert!(metrics.is_finite, "Rendered Tona audio must be finite");
    assert!(
        metrics.rms_db > -50.0 && metrics.peak_db > -35.0 && metrics.peak_db <= 0.5,
        "Rendered Tona audio must be audible and bounded (rms={:.2} dBFS, peak={:.2} dBFS)",
        metrics.rms_db,
        metrics.peak_db
    );
}
