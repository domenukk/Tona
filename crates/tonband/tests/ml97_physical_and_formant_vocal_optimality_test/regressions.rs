//! Permanent adversarial regression suite for `ML.97` physical, additive, wavetable, granular,
//! and `#formant` vocal synthesis findings (items 1–9).

use std::sync::Arc;

use tonband::{
    buffer_pool::PooledBuffer,
    dsp::{
        sub_block_slicer::{MIDI_CC_ALL_NOTES_OFF, MIDI_CC_ALL_SOUND_OFF},
        vocal_synth::{
            SungSyllableNote, VocalSynthConfig, VoicePreset, synthesize_klatt_formant_phrase,
            synthesize_sung_phrase,
        },
    },
    graph::{AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
    modules::{
        additive::AdditiveNode,
        granular::GranularNode,
        modal_synth::{Material, ModalSynthNode},
        waveguide::WaveguideNode,
        wavetable::WavetableNode,
    },
};

use crate::helpers::{
    BLOCK_FRAMES, EPS_POWER, MAX_SYNTH_PITCH_ERR_CENTS, MONO_CHANNELS, SOLO_VOICES,
    STEREO_CHANNELS, VOCAL_SR, band_centroid_hz, band_power_db, build_c4_sine_sample, cc_ev,
    fine_dft_cents_error, goertzel_hann_power, max_abs_step, midi_hz, none_inputs, note_off_ev,
    note_on_ev, peak_f32, render_modal_note, render_single_word, rms_f64, voice_cfg,
};

const PATHOLOGICAL_SRS: [f64; 6] = [
    0.0,
    -48_000.0,
    f64::NAN,
    f64::INFINITY,
    f64::NEG_INFINITY,
    10.0,
];
const EIGHT_NOTE_CHORD_PROMPT: [u8; 8] = [52, 55, 59, 60, 64, 67, 71, 72];
const EIGHT_NOTE_INDEPENDENT: [u8; 8] = [52, 55, 58, 61, 65, 68, 71, 74];
const MAX_MODAL_UNITY_PEAK: f32 = 0.88;
const MIN_MODAL_UNITY_PEAK: f32 = 0.08;

fn step_granular_blocks(
    node: &mut GranularNode,
    pool: &mut AudioBufferPool,
    ctx: &ProcessContext<'_>,
    blocks: usize,
    (size_ms, density): (f32, f32),
) -> Vec<f32> {
    let mut left = Vec::with_capacity(blocks * BLOCK_FRAMES);
    for _ in 0..blocks {
        let batch = DataBatch::new(vec![
            DataValue::Control(0.05),
            DataValue::Control(0.0),
            DataValue::Control(size_ms),
            DataValue::Control(density),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
        ]);
        let res = node.process_buffer(batch, BLOCK_FRAMES, pool, ctx);
        let raw = res[0].as_audio().expect("granular audio").as_raw();
        assert!(raw.iter().all(|s| s.is_finite()));
        left.extend(raw.iter().step_by(2).copied());
        res.return_to_pool(pool);
    }
    left
}

fn new_granular_with_c4(sr: f32, size_ms: f32, density: f32) -> GranularNode {
    let mut gr = GranularNode::default();
    (gr.size, gr.density, gr.spray, gr.pan_spray, gr.max_grains) = (size_ms, density, 0.0, 0.0, 32);
    gr.handle_message(GraphMessage::LoadSample {
        note: 60,
        data: build_c4_sine_sample(sr),
        sample_rate: Some(sr),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    gr.activate(f64::from(sr), BLOCK_FRAMES);
    gr
}

#[test]
fn test_ml97_granular_channel_isolation_duplicate_noteon_chord_release_cc_and_edge_buffers() {
    let sr = 48_000.0_f32;
    let ctx = ProcessContext::new(sr, STEREO_CHANNELS, 0);
    let mut pool = AudioBufferPool::new();

    // 1. Wrong-channel NoteOff, unheld NoteOff, and duplicate NoteOn never desync gate count.
    let mut gr = new_granular_with_c4(sr, 45.0, 80.0);
    gr.handle_midi_event(note_on_ev(0, 0, 60, 0.8));
    gr.handle_midi_event(note_on_ev(8, 0, 60, 0.85));
    step_granular_blocks(&mut gr, &mut pool, &ctx, 2, (45.0, 80.0));
    assert_eq!(
        gr.midi_gate_count, 1,
        "Duplicate NoteOn must keep gate == 1"
    );

    gr.handle_midi_event(note_off_ev(0, 1, 60));
    gr.handle_midi_event(note_off_ev(4, 0, 64));
    let still_on = step_granular_blocks(&mut gr, &mut pool, &ctx, 20, (45.0, 80.0));
    assert_eq!(
        gr.midi_gate_count, 1,
        "Wrong-channel/unheld NoteOff ignored"
    );
    assert!(rms_f64(&still_on[still_on.len() / 2..]) > 0.02);

    gr.handle_midi_event(note_off_ev(0, 0, 60));
    let after_off = step_granular_blocks(&mut gr, &mut pool, &ctx, 20, (45.0, 80.0));
    assert_eq!(
        (
            gr.midi_gate_count,
            rms_f64(&after_off[after_off.len() - 512..])
        ),
        (0, 0.0)
    );

    // 2. >8-note stealing never desyncs gate count or leaves zombie slots / stuck drones.
    for note in 60u8..70 {
        gr.handle_midi_event(note_on_ev(0, 0, note, 0.75));
    }
    step_granular_blocks(&mut gr, &mut pool, &ctx, 2, (45.0, 80.0));
    assert_eq!(gr.midi_gate_count, 8);
    for note in 60u8..62 {
        gr.handle_midi_event(note_off_ev(0, 0, note));
    }
    step_granular_blocks(&mut gr, &mut pool, &ctx, 1, (45.0, 80.0));
    assert_eq!(gr.midi_gate_count, 8);
    for note in 62u8..70 {
        gr.handle_midi_event(note_off_ev(0, 0, note));
    }
    let drained = step_granular_blocks(&mut gr, &mut pool, &ctx, 18, (45.0, 80.0));
    assert_eq!(
        (gr.midi_gate_count, rms_f64(&drained[drained.len() - 512..])),
        (0, 0.0)
    );

    // 3. Partial-chord NoteOff(G4) immediately promotes C4 pitch AND C4 velocity.
    let render_sole_c4 = |c4_vel: f32, pool: &mut AudioBufferPool| -> Vec<f32> {
        let mut g = new_granular_with_c4(sr, 420.0, 2.2);
        g.max_grains = 1;
        g.handle_midi_event(note_on_ev(0, 0, 60, c4_vel));
        g.handle_midi_event(note_on_ev(1, 0, 67, 0.96));
        g.handle_midi_event(note_off_ev(2, 0, 67));
        let out = step_granular_blocks(&mut g, pool, &ctx, 175, (420.0, 2.2));
        assert_eq!((g.midi_gate_count, g.current_note), (1, 60));
        out[(0.48 * sr) as usize..(0.86 * sr) as usize].to_vec()
    };
    let c4_soft = render_sole_c4(0.38, &mut pool);
    let c4_loud = render_sole_c4(0.92, &mut pool);
    let c4_err = fine_dft_cents_error(&c4_soft, midi_hz(60), sr);
    assert!(
        c4_err.abs() <= MAX_SYNTH_PITCH_ERR_CENTS,
        "C4 pitch err {c4_err:+.2}c"
    );
    assert!(
        10.0 * (goertzel_hann_power(&c4_soft, midi_hz(60), sr)
            / goertzel_hann_power(&c4_soft, midi_hz(67), sr).max(EPS_POWER))
        .log10()
            > 30.0
    );
    assert!(
        rms_f64(&c4_loud) > rms_f64(&c4_soft) * 1.8,
        "Remaining note must keep its own velocity (soft={:.4}, loud={:.4})",
        rms_f64(&c4_soft),
        rms_f64(&c4_loud)
    );

    // 4. Channel-scoped CC 123 and CC 120 isolate channels cleanly in both directions.
    let mut gr_cc = new_granular_with_c4(sr, 70.0, 64.0);
    gr_cc.handle_midi_event(note_on_ev(0, 0, 60, 0.85));
    gr_cc.handle_midi_event(note_on_ev(0, 1, 67, 0.85));
    step_granular_blocks(&mut gr_cc, &mut pool, &ctx, 8, (70.0, 64.0));
    gr_cc.handle_midi_event(cc_ev(0, 1, MIDI_CC_ALL_NOTES_OFF));
    // Run 60 blocks (~320 ms) so ch 1 in-flight 70 ms grains fully drain while ch 0 C4 keeps spawning.
    let ch0_only = step_granular_blocks(&mut gr_cc, &mut pool, &ctx, 60, (70.0, 64.0));
    assert_eq!((gr_cc.midi_gate_count, gr_cc.current_note), (1, 60));
    let tail = &ch0_only[(0.12 * sr) as usize..];
    let c4_over_g4_db = 10.0
        * (goertzel_hann_power(tail, midi_hz(60), sr)
            / goertzel_hann_power(tail, midi_hz(67), sr).max(EPS_POWER))
        .log10();
    assert!(
        c4_over_g4_db > 25.0,
        "CC 123 on ch 1 must stop G4 while keeping ch 0 C4 (+{c4_over_g4_db:.1} dB)"
    );
    // Reverse check: CC 120 on ch 2 kills ch 2 immediately while ch 0 grains survive; CC 120 on ch 0 silences ch 0.
    gr_cc.handle_midi_event(note_on_ev(0, 2, 72, 0.9));
    step_granular_blocks(&mut gr_cc, &mut pool, &ctx, 3, (70.0, 64.0));
    gr_cc.handle_midi_event(cc_ev(0, 2, MIDI_CC_ALL_SOUND_OFF));
    let after_cc120_ch2 = step_granular_blocks(&mut gr_cc, &mut pool, &ctx, 4, (70.0, 64.0));
    assert!(gr_cc.midi_gate_count == 1 && rms_f64(&after_cc120_ch2) > 0.02);
    gr_cc.handle_midi_event(cc_ev(0, 0, MIDI_CC_ALL_SOUND_OFF));
    let silenced = step_granular_blocks(&mut gr_cc, &mut pool, &ctx, 2, (70.0, 64.0));
    assert_eq!((gr_cc.midi_gate_count, rms_f64(&silenced)), (0, 0.0));

    // 5. Empty, 1-sample mono, and 1-frame stereo buffers never panic and track gate cleanly.
    for (samples, channels) in [
        (vec![], 1usize),
        (vec![0.75_f32], 1usize),
        (vec![0.5_f32, -0.5_f32], 2usize),
    ] {
        let mut edge = GranularNode::default();
        edge.activate(f64::from(sr), BLOCK_FRAMES);
        edge.handle_message(GraphMessage::LoadSample {
            note: 60,
            data: Arc::new(samples),
            sample_rate: Some(sr),
            channels: Some(channels),
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        });
        edge.handle_midi_event(note_on_ev(0, 0, 60, 0.9));
        let s1 = step_granular_blocks(&mut edge, &mut pool, &ctx, 2, (80.0, 40.0));
        assert_eq!((edge.midi_gate_count, rms_f64(&s1)), (1, 0.0));
        edge.handle_midi_event(note_off_ev(0, 0, 60));
        let s2 = step_granular_blocks(&mut edge, &mut pool, &ctx, 1, (80.0, 40.0));
        assert_eq!((edge.midi_gate_count, rms_f64(&s2)), (0, 0.0));
    }
}

#[test]
fn test_ml97_pathological_sample_rates_nan_params_and_tuning_recovery() {
    let mut pool = AudioBufferPool::new();
    let mut wg = WaveguideNode::default();
    let mut md = ModalSynthNode::default();
    md.material = Material::MarimbaBar as u8 as f32;
    let mut ad = AdditiveNode::default();
    (
        ad.partials_count,
        ad.blur,
        ad.shimmer,
        ad.spread,
        ad.percussion,
    ) = (12.0, 0.45, 0.55, 0.4, 0.6);
    ad.magnitudes[18] = 0.35;
    let mut wt = WavetableNode {
        midi_controlled: 1.0,
        morph: 0.4,
        ..WavetableNode::default()
    };
    let mut gr = new_granular_with_c4(48_000.0, 120.0, 48.0);
    wg.activate(48_000.0, BLOCK_FRAMES);
    md.activate(48_000.0, BLOCK_FRAMES);
    ad.activate(48_000.0, BLOCK_FRAMES);
    wt.activate(48_000.0, BLOCK_FRAMES);
    for n in [60u8, 64] {
        let ev = note_on_ev(0, 0, n, 0.86);
        wg.handle_midi_event(ev);
        md.handle_midi_event(ev);
        ad.handle_midi_event(ev);
        wt.handle_midi_event(ev);
        gr.handle_midi_event(ev);
    }

    for &bad_sr in &PATHOLOGICAL_SRS {
        let mut ctx = ProcessContext::new(48_000.0, STEREO_CHANNELS, 0);
        ctx.sample_rate = bad_sr;
        let wo = wg.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS)),
                DataValue::None,
                DataValue::Control(330.0),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        let mo = md.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS)),
                DataValue::None,
                DataValue::Control(440.0),
                DataValue::Control(0.65),
                DataValue::Control(0.75),
                DataValue::Control(Material::MarimbaBar as u8 as f32),
                DataValue::Control(1.0),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        let ao = ad.process_buffer(
            DataBatch::new(vec![
                DataValue::None,
                DataValue::Control(f32::NAN),
                DataValue::Control(f32::INFINITY),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        let mut wt_in = none_inputs(11);
        wt_in[1] = DataValue::Control(0.4);
        wt_in[10] = DataValue::Control(1.0);
        let to = wt.process_buffer(DataBatch::new(wt_in), BLOCK_FRAMES, &mut pool, &ctx);
        let go = gr.process_buffer(
            DataBatch::new(vec![
                DataValue::Control(0.1),
                DataValue::Control(0.05),
                DataValue::Control(120.0),
                DataValue::Control(48.0),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        for (name, out) in [
            ("Waveguide", wo),
            ("ModalSynth", mo),
            ("Additive", ao),
            ("Wavetable", to),
            ("Granular", go),
        ] {
            assert!(
                out[0]
                    .as_audio()
                    .expect("a")
                    .as_raw()
                    .iter()
                    .all(|s| s.is_finite()),
                "{name} non-finite @ sr={bad_sr}"
            );
            out.return_to_pool(&mut pool);
        }
    }

    let good_ctx = ProcessContext::new(48_000.0, STEREO_CHANNELS, 0);
    let retrigger = note_on_ev(0, 0, 67, 0.9);
    wg.handle_midi_event(retrigger);
    md.handle_midi_event(retrigger);
    ad.handle_midi_event(retrigger);
    wt.handle_midi_event(retrigger);
    gr.handle_midi_event(retrigger);
    let mod_phase_before = ad.mod_phase;
    assert!(mod_phase_before.is_finite() && ad.phases.iter().all(|p| p.is_finite()));
    let (mut ad_rec, mut wg_rec) = (vec![], vec![]);
    for _ in 0..16 {
        let wo = wg.process_buffer(
            DataBatch::new(vec![DataValue::Audio(
                pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS),
            )]),
            BLOCK_FRAMES,
            &mut pool,
            &good_ctx,
        );
        let ao = ad.process_buffer(
            DataBatch::new(vec![
                DataValue::None,
                DataValue::Control(1.0),
                DataValue::Control(0.45),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &good_ctx,
        );
        wg_rec.extend_from_slice(wo[0].as_audio().expect("wg").as_raw());
        ad_rec.extend_from_slice(ao[0].as_audio().expect("ad").as_raw());
        wo.return_to_pool(&mut pool);
        ao.return_to_pool(&mut pool);
    }
    assert!(wg_rec.iter().all(|s| s.is_finite()) && rms_f64(&wg_rec) > 0.01);
    assert!(ad_rec.iter().all(|s| s.is_finite()) && rms_f64(&ad_rec) > 0.02);
    assert!(ad.mod_phase.is_finite() && (ad.mod_phase - mod_phase_before).abs() > 0.1);

    let scl = b"! ji.scl\n3\n5/4\n3/2\n2/1\n".to_vec();
    ad.handle_message(GraphMessage::LoadScl { data: scl.clone() });
    wt.handle_message(GraphMessage::LoadScl { data: scl });
    ad.handle_midi_event(note_on_ev(0, 0, 127, 0.8));
    wt.handle_midi_event(note_on_ev(0, 0, 127, 0.8));
    let ao = ad.process_buffer(
        DataBatch::new(vec![DataValue::None]),
        BLOCK_FRAMES,
        &mut pool,
        &good_ctx,
    );
    let mut wt_in = none_inputs(11);
    wt_in[10] = DataValue::Control(1.0);
    let to = wt.process_buffer(DataBatch::new(wt_in), BLOCK_FRAMES, &mut pool, &good_ctx);
    assert!(
        ao[0]
            .as_audio()
            .expect("ad")
            .as_raw()
            .iter()
            .all(|s| s.is_finite())
    );
    assert!(
        to[0]
            .as_audio()
            .expect("wt")
            .as_raw()
            .iter()
            .all(|s| s.is_finite())
    );
    ao.return_to_pool(&mut pool);
    to.return_to_pool(&mut pool);
}

fn assert_eight_notes_retained_after_primary_release(chord: [u8; 8], off_chord_ref: u8) {
    let sr = 48_000.0_f32;
    let ctx = ProcessContext::new(sr, STEREO_CHANNELS, 0);
    let mut pool = AudioBufferPool::new();
    let mut wt = WavetableNode {
        midi_controlled: 1.0,
        morph: 0.0,
        attack: 0.005,
        decay: 0.4,
        sustain: 0.9,
        release: 1.8,
        ..WavetableNode::default()
    };
    let mut wg = WaveguideNode::default();
    (wg.feedback, wg.damping, wg.body_size, wg.tone, wg.exciter) = (0.999, 0.35, 0.4, 0.9, 0.7);
    let mut md = ModalSynthNode::default();
    (md.material, md.damping, md.brightness) = (Material::TonaBar as u8 as f32, 0.88, 0.72);
    let mut ad = AdditiveNode::default();
    (ad.partials_count, ad.attack, ad.sustain, ad.release) = (1.0, 0.005, 0.9, 1.8);
    wt.activate(f64::from(sr), BLOCK_FRAMES);
    wg.activate(f64::from(sr), BLOCK_FRAMES);
    md.activate(f64::from(sr), BLOCK_FRAMES);
    ad.activate(f64::from(sr), BLOCK_FRAMES);

    let step_all = |wt: &mut WavetableNode,
                    wg: &mut WaveguideNode,
                    md: &mut ModalSynthNode,
                    ad: &mut AdditiveNode,
                    pool: &mut AudioBufferPool,
                    blocks: usize| {
        let (mut tv, mut wv, mut mv, mut av) = (vec![], vec![], vec![], vec![]);
        for _ in 0..blocks {
            let mut wt_in = none_inputs(11);
            wt_in[1] = DataValue::Control(0.0);
            wt_in[10] = DataValue::Control(1.0);
            let to = wt.process_buffer(DataBatch::new(wt_in), BLOCK_FRAMES, pool, &ctx);
            let wo = wg.process_buffer(
                DataBatch::new(vec![
                    DataValue::Audio(pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS)),
                    DataValue::None,
                    DataValue::Control(440.0),
                    DataValue::Control(0.35),
                    DataValue::Control(0.999),
                    DataValue::Control(0.0),
                    DataValue::Control(0.2),
                    DataValue::Control(0.0),
                    DataValue::Control(1.0),
                    DataValue::Control(0.7),
                    DataValue::Control(0.4),
                    DataValue::Control(0.9),
                ]),
                BLOCK_FRAMES,
                pool,
                &ctx,
            );
            let mo = md.process_buffer(
                DataBatch::new(vec![
                    DataValue::Audio(pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS)),
                    DataValue::None,
                    DataValue::Control(440.0),
                    DataValue::Control(0.88),
                    DataValue::Control(0.72),
                    DataValue::Control(Material::TonaBar as u8 as f32),
                    DataValue::Control(1.0),
                ]),
                BLOCK_FRAMES,
                pool,
                &ctx,
            );
            let ao = ad.process_buffer(
                DataBatch::new(vec![DataValue::None]),
                BLOCK_FRAMES,
                pool,
                &ctx,
            );
            for (dst, out) in [
                (&mut tv, &to),
                (&mut wv, &wo),
                (&mut mv, &mo),
                (&mut av, &ao),
            ] {
                let raw = out[0].as_audio().expect("audio").as_raw();
                dst.extend(
                    raw.as_chunks::<2>()
                        .0
                        .iter()
                        .map(|&[l, r]| f32::midpoint(l, r)),
                );
            }
            for out in [to, wo, mo, ao] {
                out.return_to_pool(pool);
            }
        }
        (tv, wv, mv, av)
    };

    let on48 = note_on_ev(0, 0, 48, 0.85);
    wt.handle_midi_event(on48);
    wg.handle_midi_event(on48);
    md.handle_midi_event(on48);
    ad.handle_midi_event(on48);
    step_all(&mut wt, &mut wg, &mut md, &mut ad, &mut pool, 6);
    let off48 = note_off_ev(0, 0, 48);
    wt.handle_midi_event(off48);
    wg.handle_midi_event(off48);
    md.handle_midi_event(off48);
    ad.handle_midi_event(off48);
    let rel_tail = step_all(&mut wt, &mut wg, &mut md, &mut ad, &mut pool, 2);
    for &note in &chord {
        let ev = note_on_ev(0, 0, note, 0.82);
        wt.handle_midi_event(ev);
        wg.handle_midi_event(ev);
        md.handle_midi_event(ev);
        ad.handle_midi_event(ev);
    }
    let chord_out = step_all(&mut wt, &mut wg, &mut md, &mut ad, &mut pool, 96);
    assert_eq!(
        (wt.active_voices(), wg.active_voices(), md.active_voices()),
        (8, 8, 8)
    );
    assert!(ad.active_voices() >= 8);
    for (name, pre, buf) in [
        ("Wavetable", &rel_tail.0, &chord_out.0),
        ("Waveguide", &rel_tail.1, &chord_out.1),
        ("ModalSynth", &rel_tail.2, &chord_out.2),
        ("Additive", &rel_tail.3, &chord_out.3),
    ] {
        let boundary = (*pre.last().expect("pre") - buf[0]).abs();
        assert!(boundary < 0.45 && max_abs_step(buf) < 0.50, "{name} click");
        let seg = &buf[(0.05 * sr) as usize..];
        let floor = goertzel_hann_power(seg, midi_hz(off_chord_ref), sr);
        let c3_rel = goertzel_hann_power(seg, midi_hz(48), sr);
        for &note in &chord {
            let p = goertzel_hann_power(seg, midi_hz(note), sr);
            let snr_db = 10.0 * (p / floor.max(EPS_POWER)).log10();
            assert!(
                snr_db >= 10.0 && (name == "Additive" || p > c3_rel * 4.0),
                "{name} note {note}: {snr_db:+.1} dB"
            );
        }
    }
}

#[test]
fn test_ml97_eight_voice_retention_after_releasing_primary_voice() {
    assert_eight_notes_retained_after_primary_release(EIGHT_NOTE_CHORD_PROMPT, 50);
    assert_eight_notes_retained_after_primary_release(EIGHT_NOTE_INDEPENDENT, 50);
}

#[test]
fn test_ml97_modal_unity_gain_headroom_physical_ratios_and_release_damping() {
    let sr = 48_000.0_f32;
    for mat in [
        Material::MarimbaBar,
        Material::TonaBar,
        Material::BronzeBell,
        Material::TimpaniHead,
    ] {
        for &note in &[48u8, 60, 72] {
            let pk = peak_f32(&render_modal_note(mat, note, 0.95, sr, 0.35));
            assert!(
                (MIN_MODAL_UNITY_PEAK..MAX_MODAL_UNITY_PEAK).contains(&pk),
                "ModalSynth({mat:?}) @ gain=1.0 note {note} peaked at {pk:.3}"
            );
        }
    }

    // Physical modal ratios: MarimbaBar (1:4:9.88), BronzeBell (0.5:1:1.189:1.5:2), Timpani (1:1.5:2:2.44).
    let marimba = render_modal_note(Material::MarimbaBar, 48, 0.92, sr, 0.25);
    let (m_f0, m_atk) = (midi_hz(48), &marimba[..(0.12 * sr) as usize]);
    let m_val =
        goertzel_hann_power(m_atk, m_f0 * 2.5, sr).max(goertzel_hann_power(m_atk, m_f0 * 7.5, sr));
    for ratio in [1.0, 4.0, 9.88] {
        assert!(10.0 * (goertzel_hann_power(m_atk, m_f0 * ratio, sr) / m_val).log10() > 12.0);
    }

    let bell = render_modal_note(Material::BronzeBell, 60, 0.92, sr, 0.45);
    let (b_f0, b_seg) = (
        midi_hz(60),
        &bell[(0.01 * sr) as usize..(0.38 * sr) as usize],
    );
    let b_val = goertzel_hann_power(b_seg, b_f0 * 0.75, sr).max(goertzel_hann_power(
        b_seg,
        b_f0 * 1.26,
        sr,
    ));
    for ratio in [0.5, 1.0, 1.1892, 1.4983, 2.0] {
        assert!(10.0 * (goertzel_hann_power(b_seg, b_f0 * ratio, sr) / b_val).log10() > 12.0);
    }

    let timp = render_modal_note(Material::TimpaniHead, 45, 0.92, sr, 0.45);
    let (t_f0, t_seg) = (
        midi_hz(45),
        &timp[(0.015 * sr) as usize..(0.35 * sr) as usize],
    );
    let t_val = goertzel_hann_power(t_seg, t_f0 * 1.20, sr).max(goertzel_hann_power(
        t_seg,
        t_f0 * 1.75,
        sr,
    ));
    for ratio in [1.0, 1.501, 1.998, 2.442] {
        assert!(10.0 * (goertzel_hann_power(t_seg, t_f0 * ratio, sr) / t_val).log10() > 10.0);
    }

    // ModalSynth & Waveguide NoteOff physical release damping + Waveguide `body_size` resonance shift.
    let render_modal_gate = |mat: Material, send_off: bool| -> Vec<f32> {
        let mut node = ModalSynthNode::default();
        (node.material, node.damping, node.brightness) = (mat as u8 as f32, 0.85, 0.75);
        node.activate(f64::from(sr), BLOCK_FRAMES);
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(sr, MONO_CHANNELS, 0);
        let mut out = Vec::new();
        for b in 0..120usize {
            if b == 0 {
                node.handle_midi_event(note_on_ev(0, 0, 60, 0.9));
            } else if send_off && b == 12 {
                node.handle_midi_event(note_off_ev(0, 0, 60));
            }
            let res = node.process_buffer(
                DataBatch::new(vec![
                    DataValue::Audio(pool.get_audio_buffer_zeroed(BLOCK_FRAMES, MONO_CHANNELS)),
                    DataValue::None,
                    DataValue::Control(440.0),
                    DataValue::Control(0.85),
                    DataValue::Control(0.75),
                    DataValue::Control(mat as u8 as f32),
                    DataValue::Control(1.0),
                ]),
                BLOCK_FRAMES,
                &mut pool,
                &ctx,
            );
            out.extend_from_slice(res[0].as_audio().expect("md").as_raw());
            res.return_to_pool(&mut pool);
        }
        out
    };
    let tail_s = (0.40 * sr) as usize;
    let (v_h, v_r) = (
        render_modal_gate(Material::TonaBar, false),
        render_modal_gate(Material::TonaBar, true),
    );
    assert!(20.0 * (rms_f64(&v_h[tail_s..]) / rms_f64(&v_r[tail_s..]).max(1e-9)).log10() > 18.0);
    let (t_h, t_r) = (
        render_modal_gate(Material::TimpaniHead, false),
        render_modal_gate(Material::TimpaniHead, true),
    );
    assert!(20.0 * (rms_f64(&t_h[tail_s..]) / rms_f64(&t_r[tail_s..]).max(1e-9)).log10() > 6.0);

    let render_wg_cfg = |body_size: f32, note: u8, send_off: bool| -> Vec<f32> {
        let mut wg = WaveguideNode::default();
        (wg.feedback, wg.damping, wg.body_size, wg.tone, wg.exciter) =
            (0.9985, 0.35, body_size, 0.9, 0.8);
        wg.activate(f64::from(sr), BLOCK_FRAMES);
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(sr, MONO_CHANNELS, 0);
        let mut out = Vec::new();
        for b in 0..100usize {
            let midi = if b == 0 {
                DataValue::Midi(PooledBuffer::new(vec![note_on_ev(0, 0, note, 0.9)]))
            } else if send_off && b == 10 {
                DataValue::Midi(PooledBuffer::new(vec![note_off_ev(0, 0, note)]))
            } else {
                DataValue::None
            };
            let res = wg.process_buffer(
                DataBatch::new(vec![
                    DataValue::Audio(pool.get_audio_buffer_zeroed(BLOCK_FRAMES, MONO_CHANNELS)),
                    midi,
                    DataValue::Control(440.0),
                    DataValue::Control(0.35),
                    DataValue::Control(0.9985),
                    DataValue::Control(0.0),
                    DataValue::Control(0.22),
                    DataValue::Control(0.0),
                    DataValue::Control(1.0),
                    DataValue::Control(0.8),
                    DataValue::Control(body_size),
                    DataValue::Control(0.9),
                ]),
                BLOCK_FRAMES,
                &mut pool,
                &ctx,
            );
            out.extend_from_slice(res[0].as_audio().expect("wg").as_raw());
            res.return_to_pool(&mut pool);
        }
        out
    };
    let (wg_h, wg_r) = (render_wg_cfg(0.5, 60, false), render_wg_cfg(0.5, 60, true));
    let wg_tail = (0.32 * sr) as usize;
    assert!(
        20.0 * (rms_f64(&wg_h[wg_tail..]) / rms_f64(&wg_r[wg_tail..]).max(1e-9)).log10() > 15.0
    );
    let (small_b, large_b) = (render_wg_cfg(0.0, 45, false), render_wg_cfg(1.0, 45, false));
    let low_vs_mid =
        |s: &[f32]| band_power_db(s, 85.0, 140.0, 16, sr) - band_power_db(s, 250.0, 380.0, 16, sr);
    assert!(low_vs_mid(&large_b) - low_vs_mid(&small_b) > 4.0);
}

#[test]
fn test_ml97_additive_single_drawbar_and_even_only_tonewheel_percussion() {
    let sr = 48_000.0_f32;
    let f0 = midi_hz(60);
    let render_cfg = |partials_count: f32, even_odd: f32, percussion: f32| -> Vec<f32> {
        let mut node = AdditiveNode::default();
        (node.partials_count, node.even_odd, node.percussion) =
            (partials_count, even_odd, percussion);
        (node.attack, node.decay, node.sustain, node.release) = (0.002, 0.1, 1.0, 0.1);
        node.activate(f64::from(sr), BLOCK_FRAMES);
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(sr, MONO_CHANNELS, 0);
        node.handle_midi_event(note_on_ev(0, 0, 60, 0.9));
        let mut out = Vec::with_capacity(110 * BLOCK_FRAMES);
        for _ in 0..110 {
            let res = node.process_buffer(
                DataBatch::new(vec![DataValue::None]),
                BLOCK_FRAMES,
                &mut pool,
                &ctx,
            );
            out.extend_from_slice(res[0].as_audio().expect("ad").as_raw());
            res.return_to_pool(&mut pool);
        }
        out
    };
    let atk = (0.004 * sr) as usize..(0.065 * sr) as usize;
    let sus = (0.44 * sr) as usize..(0.54 * sr) as usize;

    let (dry_1, perc_1) = (render_cfg(1.0, 0.5, 0.0), render_cfg(1.0, 0.5, 0.8));
    let db_ratio = |a: f64, b: f64| 10.0 * (a / b.max(EPS_POWER)).log10();
    assert!(
        db_ratio(
            goertzel_hann_power(&perc_1[atk.clone()], 3.0 * f0, sr),
            goertzel_hann_power(&dry_1[atk.clone()], 3.0 * f0, sr),
        ) > 30.0
    );
    assert!(
        db_ratio(
            goertzel_hann_power(&perc_1[atk.clone()], 2.0 * f0, sr),
            goertzel_hann_power(&dry_1[atk.clone()], 2.0 * f0, sr),
        ) > 25.0
    );
    assert!(
        db_ratio(
            goertzel_hann_power(&perc_1[atk.clone()], 3.0 * f0, sr),
            goertzel_hann_power(&perc_1[sus.clone()], 3.0 * f0, sr),
        ) > 20.0
    );

    let (dry_ev, perc_ev) = (render_cfg(8.0, 1.0, 0.0), render_cfg(8.0, 1.0, 0.8));
    assert!(
        db_ratio(
            goertzel_hann_power(&perc_ev[atk.clone()], 3.0 * f0, sr),
            goertzel_hann_power(&dry_ev[atk.clone()], 3.0 * f0, sr),
        ) > 30.0
    );
    assert!(
        db_ratio(
            goertzel_hann_power(&perc_ev[atk], 3.0 * f0, sr),
            goertzel_hann_power(&perc_ev[sus], 3.0 * f0, sr),
        ) > 20.0
    );
}

#[test]
fn test_ml97_formant_vocal_y_glides_plosive_locus_ordering_and_voice_bar() {
    for voice in SOLO_VOICES {
        let base = voice.default_base_midi();
        let sc = f64::from(voice.formant_scale());
        let palatal_vs_central = |seg: &[f32]| -> f64 {
            band_power_db(seg, 1_650.0 * sc, 2_600.0 * sc, 24, VOCAL_SR)
                - band_power_db(seg, 680.0 * sc, 1_320.0 * sc, 20, VOCAL_SR)
        };
        let palatal_vs_back_round = |seg: &[f32]| -> f64 {
            band_power_db(seg, 1_450.0 * sc, 2_600.0 * sc, 28, VOCAL_SR)
                - band_power_db(seg, 420.0 * sc, 980.0 * sc, 20, VOCAL_SR)
        };

        // 1. Word-initial /j/ CV glides ("ya", "yes", "yet", "yo", "yum", "yak") vs "my"/"by"/"gym"/"myth".
        let ya = render_single_word(voice, "ya", base, 0.58);
        let la = render_single_word(voice, "la", base, 0.58);
        let yes = render_single_word(voice, "yes", base, 0.58);
        let yet = render_single_word(voice, "yet", base, 0.58);
        let yell = render_single_word(voice, "yell", base, 0.58);
        let yo = render_single_word(voice, "yo", base, 0.58);
        let go = render_single_word(voice, "go", base, 0.58);
        let oh = render_single_word(voice, "oh", base, 0.58);
        let yum = render_single_word(voice, "yum", base, 0.58);
        let yak = render_single_word(voice, "yak", base, 0.58);
        let gym = render_single_word(voice, "gym", base, 0.58);
        let myth = render_single_word(voice, "myth", base, 0.58);
        let my = render_single_word(voice, "my", base, 0.58);
        let by = render_single_word(voice, "by", base, 0.58);
        let glide = (0.006 * VOCAL_SR) as usize..(0.036 * VOCAL_SR) as usize;
        let body = (0.20 * VOCAL_SR) as usize..(0.38 * VOCAL_SR) as usize;
        let early = (0.10 * VOCAL_SR) as usize..(0.20 * VOCAL_SR) as usize;
        let late = (0.44 * VOCAL_SR) as usize..(0.54 * VOCAL_SR) as usize;

        let ya_glide =
            palatal_vs_central(&ya[glide.clone()]) - palatal_vs_central(&ya[body.clone()]);
        let yo_glide =
            palatal_vs_back_round(&yo[glide.clone()]) - palatal_vs_back_round(&yo[body.clone()]);
        let yo_vs_oh_onset = palatal_vs_back_round(&yo[glide])
            - palatal_vs_back_round(&oh[0..(0.036 * VOCAL_SR) as usize]);
        assert!(
            ya_glide > 3.5 && yo_glide > 1.5 && yo_vs_oh_onset > 3.5,
            "{voice:?} /j/ CV glide failed: ya={ya_glide:+.1} dB, yo={yo_glide:+.1} dB, yo_vs_oh={yo_vs_oh_onset:+.1} dB"
        );
        // Nuclear vowels settle onto true /ɑ/, /ɛ/, /oʊ/, /ʌ/, /æ/ (matching `la`, `go`, `yet`, `yell`).
        let ya_la =
            (palatal_vs_central(&ya[body.clone()]) - palatal_vs_central(&la[body.clone()])).abs();
        let yo_go = (palatal_vs_back_round(&yo[body.clone()])
            - palatal_vs_back_round(&go[body.clone()]))
        .abs();
        let yes_yet =
            (palatal_vs_central(&yes[body.clone()]) - palatal_vs_central(&yet[body.clone()])).abs();
        let yes_yell = (palatal_vs_central(&yes[body.clone()])
            - palatal_vs_central(&yell[body.clone()]))
        .abs();
        assert!(
            ya_la < 2.0 && yo_go < 2.0 && yes_yet < 2.0 && yes_yell < 2.0,
            "{voice:?} vowel convergence: |ya-la|={ya_la:.2}, |yo-go|={yo_go:.2}, |yes-yet|={yes_yet:.2}, |yes-yell|={yes_yell:.2}"
        );
        assert!(
            palatal_vs_central(&gym[body.clone()]) > palatal_vs_central(&ya[body.clone()]) + 6.0
                && palatal_vs_central(&myth[body.clone()])
                    > palatal_vs_central(&yum[body.clone()]) + 5.0
                && palatal_vs_back_round(&yes[body.clone()])
                    > palatal_vs_back_round(&yo[body.clone()]) + 6.0
                && palatal_vs_central(&yak[body.clone()]) > palatal_vs_central(&ya[body]) + 2.5,
            "{voice:?} /j/-onset nuclear vowel distinction failed"
        );
        for (lbl, buf) in [("my", &my), ("by", &by)] {
            assert!(
                palatal_vs_central(&buf[late.clone()])
                    > palatal_vs_central(&buf[early.clone()]) + 5.0,
                "{voice:?} `{lbl}` must retain rising /aɪ/ diphthong"
            );
        }

        // 1b. Standalone `synthesize_klatt_formant_phrase` must also classify `/j/`-onset nuclear vowels.
        let render_klatt = |word: &str| -> Vec<f32> {
            synthesize_klatt_formant_phrase(
                &VocalSynthConfig {
                    text: String::from(word),
                    voice,
                    sample_rate: VOCAL_SR,
                    base_midi: base,
                    syllable_duration_secs: 0.58,
                    ..VocalSynthConfig::default()
                },
                vec![String::from(word)],
            )
            .pcm
        };
        let k_ya = render_klatt("ya");
        let k_la = render_klatt("la");
        let k_yes = render_klatt("yes");
        let k_yet = render_klatt("yet");
        let k_yo = render_klatt("yo");
        let k_go = render_klatt("go");
        let k_yum = render_klatt("yum");
        let k_yak = render_klatt("yak");
        let k_gym = render_klatt("gym");
        let k_myth = render_klatt("myth");
        let k_body = (0.20 * VOCAL_SR) as usize..(0.38 * VOCAL_SR) as usize;
        assert!(
            (palatal_vs_central(&k_ya[k_body.clone()]) - palatal_vs_central(&k_la[k_body.clone()]))
                .abs()
                < 2.5
                && (palatal_vs_back_round(&k_yo[k_body.clone()])
                    - palatal_vs_back_round(&k_go[k_body.clone()]))
                .abs()
                    < 2.5
                && (palatal_vs_central(&k_yes[k_body.clone()])
                    - palatal_vs_central(&k_yet[k_body.clone()]))
                .abs()
                    < 2.5
                && palatal_vs_central(&k_gym[k_body.clone()])
                    > palatal_vs_central(&k_ya[k_body.clone()]) + 6.0
                && palatal_vs_central(&k_myth[k_body.clone()])
                    > palatal_vs_central(&k_yum[k_body.clone()]) + 5.0
                && palatal_vs_back_round(&k_yes[k_body.clone()])
                    > palatal_vs_back_round(&k_yo[k_body.clone()]) + 6.0
                && palatal_vs_central(&k_yak[k_body.clone()])
                    > palatal_vs_central(&k_ya[k_body]) + 2.5,
            "{voice:?} synthesize_klatt_formant_phrase /j/-onset vowel classification failed"
        );

        // 2. Unvoiced plosive `/p, k, t/` burst spectral locus ordering: bilabial < velar < alveolar.
        let pa = render_single_word(voice, "pa", base, 0.50);
        let ka = render_single_word(voice, "ka", base, 0.50);
        let ta = render_single_word(voice, "ta", base, 0.50);
        let burst = 0..(0.022 * VOCAL_SR) as usize;
        let c_p = band_centroid_hz(&pa[burst.clone()], 500.0, 7_200.0, 48, VOCAL_SR);
        let c_k = band_centroid_hz(&ka[burst.clone()], 500.0, 7_200.0, 48, VOCAL_SR);
        let c_t = band_centroid_hz(&ta[burst], 500.0, 7_200.0, 48, VOCAL_SR);
        assert!(
            c_p + 250.0 < c_k && c_k + 450.0 < c_t,
            "{voice:?} /p,k,t/ locus"
        );

        // 3. Voiced plosives `/b, d, g/` exhibit strong low voice bar over unvoiced `/p, t, k/`.
        for (vw, uw) in [("ba", "pa"), ("da", "ta"), ("ga", "ka")] {
            let (vb, uv) = (
                render_single_word(voice, vw, base, 0.50),
                render_single_word(voice, uw, base, 0.50),
            );
            let clos = 0..(0.022 * VOCAL_SR) as usize;
            assert!(
                band_power_db(&vb[clos.clone()], 90.0, 380.0, 16, VOCAL_SR)
                    > band_power_db(&uv[clos], 90.0, 380.0, 16, VOCAL_SR) + 10.0,
                "{voice:?} `{vw}` vs `{uw}` voice bar"
            );
        }
    }
}

#[test]
fn test_ml97_choir_singers_formant_presence_cathedral_air_and_lr_balance() {
    let notes = [
        SungSyllableNote {
            text: String::from("aah"),
            midi_note: 60,
            start_sec: 0.0,
            duration_sec: 0.90,
            velocity: 0.85,
        },
        SungSyllableNote {
            text: String::from("ooh"),
            midi_note: 64,
            start_sec: 0.90,
            duration_sec: 0.90,
            velocity: 0.85,
        },
    ];
    let choir = synthesize_sung_phrase(&voice_cfg(VoicePreset::Choir), &notes, 1.85, VOCAL_SR);
    assert!(
        choir.left.iter().chain(&choir.right).all(|s| s.is_finite()),
        "#choir rendered non-finite samples"
    );

    let (rms_l, rms_r) = (rms_f64(&choir.left), rms_f64(&choir.right));
    let lr_diff_db = (20.0 * (rms_l / rms_r.max(1.0e-12)).log10()).abs();
    assert!(
        lr_diff_db < 0.25,
        "#choir L/R stereo balance must stay < 0.25 dB, got {lr_diff_db:.3} dB (L={rms_l:.4}, R={rms_r:.4})"
    );

    let win = (0.08 * VOCAL_SR) as usize..(1.72 * VOCAL_SR) as usize;
    let seg = &choir.left[win];
    let db_500 = band_power_db(seg, 350.0, 700.0, 36, VOCAL_SR);
    let db_sf = band_power_db(seg, 2_800.0, 3_600.0, 36, VOCAL_SR);
    let db_4k = band_power_db(seg, 2_800.0, 5_000.0, 44, VOCAL_SR);
    let db_8k = band_power_db(seg, 5_600.0, 11_300.0, 48, VOCAL_SR);
    let db_air_5_14k = band_power_db(seg, 5_000.0, 14_000.0, 56, VOCAL_SR);

    let rel_sf_db = db_sf - db_500;
    let rel_4k_db = db_4k - db_500;
    let rel_8k_db = db_8k - db_500;
    let rel_air_db = db_air_5_14k - db_500;
    println!(
        "ML97_CHOIR | lr_diff={lr_diff_db:.3} dB | sf_re_500={rel_sf_db:+.2} dB | 4k_re_500={rel_4k_db:+.2} dB | 8k_re_500={rel_8k_db:+.2} dB | air5_14k_re_500={rel_air_db:+.2} dB"
    );
    assert!(
        rel_sf_db >= -24.0 && rel_4k_db >= -24.0,
        "#choir 2.8-3.6 kHz singer's formant / 4 kHz band must be >= -24 dB re 500 Hz, got sf={rel_sf_db:+.1} dB, 4k={rel_4k_db:+.1} dB"
    );
    assert!(
        rel_8k_db >= -34.0 && rel_air_db >= -34.0,
        "#choir 5-14 kHz aspirate breath air / 8 kHz band must be >= -34 dB re 500 Hz, got 8k={rel_8k_db:+.1} dB, 5-14k={rel_air_db:+.1} dB"
    );

    // Standalone Klatt phrase synthesizer (`VoicePreset::Choir`) must also carry singer's formant & air.
    let klatt_cfg = VocalSynthConfig {
        text: String::from("aah ooh"),
        voice: VoicePreset::Choir,
        sample_rate: VOCAL_SR,
        base_midi: 60,
        syllable_duration_secs: 0.70,
        ..VocalSynthConfig::default()
    };
    let klatt =
        synthesize_klatt_formant_phrase(&klatt_cfg, vec![String::from("aah"), String::from("ooh")]);
    let k_seg = &klatt.pcm[(0.06 * VOCAL_SR) as usize..(1.30 * VOCAL_SR) as usize];
    let k_500 = band_power_db(k_seg, 350.0, 700.0, 36, VOCAL_SR);
    let k_4k = band_power_db(k_seg, 2_800.0, 5_000.0, 44, VOCAL_SR);
    let k_8k = band_power_db(k_seg, 5_600.0, 11_300.0, 48, VOCAL_SR);
    assert!(
        (k_4k - k_500) >= -24.0 && (k_8k - k_500) >= -34.0,
        "Klatt #choir failed presence/air: 4k_re_500={:+.1} dB, 8k_re_500={:+.1} dB",
        k_4k - k_500,
        k_8k - k_500
    );
}

fn step_additive_left(
    ad: &mut AdditiveNode,
    pool: &mut AudioBufferPool,
    ctx: &ProcessContext<'_>,
    blocks: usize,
    dst: &mut Vec<f32>,
) {
    for _ in 0..blocks {
        let ao = ad.process_buffer(
            DataBatch::new(vec![DataValue::None]),
            BLOCK_FRAMES,
            pool,
            ctx,
        );
        dst.extend(
            ao[0]
                .as_audio()
                .expect("ad")
                .as_raw()
                .iter()
                .step_by(2)
                .copied(),
        );
        ao.return_to_pool(pool);
    }
}

#[test]
fn test_ml97_additive_16voice_20partial_polyphony_and_click_free_chord_stealing() {
    const EXPECTED_ADDITIVE_VOICES: usize = 16;
    const ORGAN_PARTIALS: f32 = 20.0;
    const MAX_ORGAN_CHORD_STEP: f32 = 0.22;
    const MAX_ORGAN_STEAL_RATIO: f32 = 1.25;
    const MAX_ORGAN_ACCEL_D2: f32 = 0.15;

    assert_eq!(
        tonband::modules::additive::MAX_ADDITIVE_VOICES,
        EXPECTED_ADDITIVE_VOICES
    );
    let sr = 48_000.0_f32;
    let ctx = ProcessContext::new(sr, STEREO_CHANNELS, 0);
    let mut pool = AudioBufferPool::new();
    let mut ad = AdditiveNode::default();
    ad.set_parameter("partials_count", DataValue::Control(ORGAN_PARTIALS));
    (ad.tilt, ad.even_odd, ad.percussion, ad.gain) = (0.72, 0.46, 0.42, 0.85);
    (ad.attack, ad.decay, ad.sustain, ad.release) = (0.005, 0.16, 0.92, 0.07);
    assert_eq!(
        ad.get_parameter("partials_count"),
        Some(DataValue::Control(ORGAN_PARTIALS))
    );
    ad.activate(f64::from(sr), BLOCK_FRAMES);

    let organ_chords: [[u8; 5]; 3] = [
        [53, 57, 60, 63, 67],
        [55, 59, 62, 65, 69],
        [48, 52, 55, 58, 62],
    ];
    let mut organ_l = Vec::new();
    for (ci, chord) in organ_chords.iter().enumerate() {
        if ci > 0 {
            for &prev in &organ_chords[ci - 1] {
                ad.handle_midi_event(note_off_ev(0, 0, prev));
            }
        }
        for &n in chord {
            ad.handle_midi_event(note_on_ev(0, 0, n, 0.86));
        }
        step_additive_left(&mut ad, &mut pool, &ctx, 36, &mut organ_l);
    }
    let last_chord = &organ_l[(0.42 * sr) as usize..(0.55 * sr) as usize];
    let h15_e3 = goertzel_hann_power(last_chord, midi_hz(52) * 15.0, sr);
    let mut ad8 = AdditiveNode::default();
    ad8.set_parameter("partials_count", DataValue::Control(8.0));
    (ad8.tilt, ad8.even_odd, ad8.sustain) = (0.72, 0.46, 0.92);
    ad8.activate(f64::from(sr), BLOCK_FRAMES);
    for &n in &organ_chords[2] {
        ad8.handle_midi_event(note_on_ev(0, 0, n, 0.86));
    }
    let mut ref8_l = Vec::new();
    step_additive_left(&mut ad8, &mut pool, &ctx, 36, &mut ref8_l);
    let h15_ref8 = goertzel_hann_power(
        &ref8_l[(0.04 * sr) as usize..(0.17 * sr) as usize],
        midi_hz(52) * 15.0,
        sr,
    );
    assert!(
        10.0 * (h15_e3 / h15_ref8.max(EPS_POWER)).log10() > 25.0,
        "Upper drawbar partials 13..=20 must render polyphonically across chord voices"
    );
    let chord_step = max_abs_step(&organ_l);
    assert!(
        chord_step <= MAX_ORGAN_CHORD_STEP,
        "Organ 5-note chord step {chord_step:.4} > {MAX_ORGAN_CHORD_STEP}"
    );
    let pre_steal_len = organ_l.len();
    for n in 48u8..66 {
        ad.handle_midi_event(note_on_ev(0, 0, n, 0.85));
    }
    step_additive_left(&mut ad, &mut pool, &ctx, 24, &mut organ_l);
    assert_eq!(ad.active_voices() as usize, EXPECTED_ADDITIVE_VOICES);
    let steal_step = max_abs_step(&organ_l[pre_steal_len.saturating_sub(4)..]);
    let max_d2 = organ_l
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        steal_step <= chord_step * MAX_ORGAN_STEAL_RATIO && max_d2 <= MAX_ORGAN_ACCEL_D2,
        "Organ 18-note steal step={steal_step:.4} vs chord={chord_step:.4}, d2={max_d2:.4}"
    );
}

#[test]
fn test_ml97_modal_bronze_bell_timpani_balance_and_marimba_rosewood_clarity() {
    const MIN_BELL_CENTROID_HZ: f64 = 650.0;
    const MIN_BELL_TIMP_DUET_CENTROID_HZ: f64 = 420.0;
    const MIN_MARIMBA_ATK_CENTROID_HZ: f64 = 620.0;
    const MIN_MARIMBA_CREST_DB: f64 = 12.0;

    let sr = 48_000.0_f32;
    let mut pool = AudioBufferPool::new();
    let mut render_md_cfg = |mat: Material, note: u8, damp: f32, bright: f32, dur_s: f32| {
        let mut node = ModalSynthNode::default();
        (node.material, node.damping, node.brightness) = (mat as u8 as f32, damp, bright);
        node.activate(f64::from(sr), BLOCK_FRAMES);
        let mono_ctx = ProcessContext::new(sr, MONO_CHANNELS, 0);
        let blocks = ((dur_s * sr) as usize / BLOCK_FRAMES).max(8);
        let mut out = Vec::with_capacity(blocks * BLOCK_FRAMES);
        for b in 0..blocks {
            if b == 0 {
                node.handle_midi_event(note_on_ev(0, 0, note, 0.88));
            }
            let res = node.process_buffer(
                DataBatch::new(vec![
                    DataValue::Audio(pool.get_audio_buffer_zeroed(BLOCK_FRAMES, MONO_CHANNELS)),
                    DataValue::None,
                    DataValue::Control(440.0),
                    DataValue::Control(damp),
                    DataValue::Control(bright),
                    DataValue::Control(mat as u8 as f32),
                    DataValue::Control(1.0),
                ]),
                BLOCK_FRAMES,
                &mut pool,
                &mono_ctx,
            );
            out.extend_from_slice(res[0].as_audio().expect("md").as_raw());
            res.return_to_pool(&mut pool);
        }
        out
    };
    let bell_d4 = render_md_cfg(Material::BronzeBell, 62, 0.36, 0.82, 1.2);
    let timp_d2 = render_md_cfg(Material::TimpaniHead, 38, 0.36, 0.78, 1.2);
    let duet: Vec<f32> = bell_d4
        .iter()
        .zip(&timp_d2)
        .map(|(&b, &t)| 0.85 * b + 0.85 * t)
        .collect();
    let stft_win = 512..2_560;
    let bell_cent = band_centroid_hz(&bell_d4[stft_win.clone()], 120.0, 5_500.0, 256, sr);
    let duet_cent = band_centroid_hz(&duet[stft_win], 50.0, 5_500.0, 256, sr);
    assert!(
        bell_cent >= MIN_BELL_CENTROID_HZ && duet_cent >= MIN_BELL_TIMP_DUET_CENTROID_HZ,
        "BronzeBell/Timpani muffled: bell_cent={bell_cent:.1} Hz, duet_cent={duet_cent:.1} Hz"
    );

    let mar_c4 = render_md_cfg(Material::MarimbaBar, 60, 0.42, 0.88, 2.0);
    let mar_atk_cent = band_centroid_hz(&mar_c4[..(0.08 * sr) as usize], 200.0, 5_000.0, 48, sr);
    let mar_crest = 20.0 * (f64::from(peak_f32(&mar_c4)) / rms_f64(&mar_c4).max(1e-9)).log10();
    assert!(
        mar_atk_cent >= MIN_MARIMBA_ATK_CENTROID_HZ && mar_crest >= MIN_MARIMBA_CREST_DB,
        "MarimbaBar attack centroid={mar_atk_cent:.1} Hz, crest={mar_crest:.2} dB"
    );
}
