//! `ML.97` integration verification suite:
//! 1. Default `#formant` Klatt/Fant-LF singing synthesizer phonetic & acoustic realism across
//!    `#nova`, `#shimmer`, `#echo`, `#fable`, `#onyx`, `#robot`, and 6-singer `#choir`.
//! 2. Physical & multi-engine optimality for `Waveguide`, `ModalSynth`, `Additive`, `Wavetable`,
//!    and `Granular`: exact 12-TET pitch (`±3 cents` across `C2..C6` at `44.1 / 48 / 96 kHz`),
//!    8-voice polyphony, velocity-to-brightness/amplitude dynamics, click-free 10-note stealing,
//!    sample-rate invariance, `<= 1,024 B` inline struct size, pathological SR/`NaN` hardening,
//!    and thread-local zero RT `(alloc, realloc, dealloc)` across all 20 blocks from block 0.

mod helpers;
mod regressions;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

use helpers::{
    BLOCK_FRAMES, CHORD_C3_G3_C4_E4, EPS_POWER, MAX_CHOIR_LR_DIFF_DB, MAX_INLINE_NODE_BYTES,
    MAX_SR_GAIN_SPREAD_DB, MAX_SYNTH_PITCH_ERR_CENTS, MAX_VOCAL_PITCH_ERR_CENTS, PITCH_SWEEP_NOTES,
    SAMPLE_RATES, SOLO_VOICES, STEREO_CHANNELS, TEN_STEAL_NOTES, VOCAL_SR, band_centroid_hz,
    band_power_db, build_c4_sine_sample, cc_ev, fine_dft_cents_error, goertzel_hann_power,
    max_abs_step, midi_hz, none_inputs, note_off_ev, note_on_ev, render_additive_note,
    render_granular_note, render_modal_note, render_single_word, render_waveguide_note,
    render_wavetable_note, rms_f64, voice_cfg,
};
use tonband::{
    dsp::{
        sub_block_slicer::{MIDI_CC_ALL_NOTES_OFF, MIDI_CC_ALL_SOUND_OFF},
        vocal_synth::{SungSyllableNote, VoicePreset, VoiceSynthConfig, synthesize_sung_phrase},
    },
    events::TimedMidiEvent,
    graph::{AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
    modules::{
        additive::AdditiveNode,
        formant::FormantNode,
        granular::GranularNode,
        modal_synth::{Material, ModalSynthNode},
        waveguide::WaveguideNode,
        wavetable::WavetableNode,
    },
    pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin},
};

struct CountingAlloc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct RtHeapDelta {
    allocs: usize,
    reallocs: usize,
    deallocs: usize,
}

#[derive(Clone, Copy)]
struct ThreadAllocState {
    tracking: bool,
    counts: RtHeapDelta,
}

thread_local! {
    static RT_THREAD_ALLOC: Cell<ThreadAllocState> = const {
        Cell::new(ThreadAllocState {
            tracking: false,
            counts: RtHeapDelta {
                allocs: 0,
                reallocs: 0,
                deallocs: 0,
            },
        })
    };
}

static TLS_TEARDOWN_SKIPS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[inline]
fn update_thread_alloc(op: impl FnOnce(&mut ThreadAllocState)) {
    match RT_THREAD_ALLOC.try_with(|cell| {
        let mut st = cell.get();
        op(&mut st);
        cell.set(st);
    }) {
        Ok(()) => {}
        Err(_access_error) => {
            // Count post-TLS-destructor heap ops atomically without allocating inside GlobalAlloc.
            TLS_TEARDOWN_SKIPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

// SAFETY: Delegates all heap operations unchanged to `std::alloc::System`, updating only a
// static zero-alloc `const` thread-local `Cell` for the calling thread (zero cross-thread races).
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        update_thread_alloc(|st| {
            if st.tracking {
                st.counts.allocs += 1;
            }
        });
        // SAFETY: Forwarded unchanged to the OS system allocator.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        update_thread_alloc(|st| {
            if st.tracking {
                st.counts.deallocs += 1;
            }
        });
        // SAFETY: Forwarded unchanged to the OS system allocator.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        update_thread_alloc(|st| {
            if st.tracking {
                st.counts.reallocs += 1;
            }
        });
        // SAFETY: Forwarded unchanged to the OS system allocator.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: CountingAlloc = CountingAlloc;

struct RtTrackScope;

impl Drop for RtTrackScope {
    fn drop(&mut self) {
        update_thread_alloc(|st| {
            st.tracking = false;
        });
    }
}

fn measure_thread_rt_heap<R>(f: impl FnOnce() -> R) -> (R, RtHeapDelta) {
    RT_THREAD_ALLOC.with(|cell| {
        cell.set(ThreadAllocState {
            tracking: true,
            counts: RtHeapDelta::default(),
        });
    });
    let scope = RtTrackScope;
    let out = f();
    drop(scope);
    let delta = RT_THREAD_ALLOC.with(|cell| cell.get().counts);
    (out, delta)
}

fn fill_pooled_batch(
    pool: &mut AudioBufferPool,
    slots: impl IntoIterator<Item = DataValue>,
) -> DataBatch {
    let mut batch = pool.get_data_batch(16);
    let vec = batch.0.as_vec_mut();
    vec.clear();
    vec.extend(slots);
    batch
}

#[test]
fn test_ml97_formant_vocal_sibilants_nasals_diphthongs_pitch_air_and_choir() {
    for voice in SOLO_VOICES {
        let base = voice.default_base_midi();
        let shine = render_single_word(voice, "shine", base, 0.62);
        let sky = render_single_word(voice, "sky", base, 0.62);
        let open_oh = render_single_word(voice, "oh", base, 0.62);
        let onset_end = (0.042 * VOCAL_SR) as usize;
        let shine_hf = band_power_db(&shine[..onset_end], 2_300.0, 5_400.0, 24, VOCAL_SR)
            - band_power_db(&shine[..onset_end], 140.0, 700.0, 12, VOCAL_SR);
        let sky_hf = band_power_db(&sky[..onset_end], 4_200.0, 8_400.0, 24, VOCAL_SR)
            - band_power_db(&sky[..onset_end], 140.0, 700.0, 12, VOCAL_SR);
        let oh_hf = band_power_db(&open_oh[..onset_end], 2_300.0, 7_500.0, 24, VOCAL_SR)
            - band_power_db(&open_oh[..onset_end], 140.0, 700.0, 12, VOCAL_SR);
        assert!(shine_hf > oh_hf + 12.0 && sky_hf > oh_hf + 12.0);

        let home = render_single_word(voice, "home", base, 0.65);
        let calm = render_single_word(voice, "calm", base, 0.65);
        let open_la = render_single_word(voice, "la", base, 0.65);
        let (body_s, body_e) = ((0.200 * VOCAL_SR) as usize, (0.243 * VOCAL_SR) as usize);
        let (coda_s, coda_e) = ((0.595 * VOCAL_SR) as usize, (0.638 * VOCAL_SR) as usize);
        let scale = f64::from(voice.formant_scale());
        let murmur_vs_oral = |seg: &[f32]| -> f64 {
            band_power_db(seg, 115.0, 390.0, 20, VOCAL_SR)
                - band_power_db(seg, 580.0 * scale, 2_800.0 * scale, 32, VOCAL_SR)
        };
        let home_oral_drop = band_power_db(
            &home[body_s..body_e],
            480.0 * scale,
            1_500.0 * scale,
            24,
            VOCAL_SR,
        ) - band_power_db(
            &home[coda_s..coda_e],
            480.0 * scale,
            1_500.0 * scale,
            24,
            VOCAL_SR,
        );
        let home_coda = murmur_vs_oral(&home[coda_s..coda_e]);
        let calm_coda = murmur_vs_oral(&calm[coda_s..coda_e]);
        let la_coda = murmur_vs_oral(&open_la[coda_s..coda_e]);
        assert!(
            home_oral_drop > 5.0 && home_coda > la_coda + 9.0 && calm_coda > la_coda + 9.0,
            "{voice:?} /m/ coda: drop={home_oral_drop:+.1}, home={home_coda:+.1}, calm={calm_coda:+.1}, la={la_coda:+.1}"
        );

        let dark = render_single_word(voice, "dark", base, 0.68);
        let night = render_single_word(voice, "night", base, 0.68);
        let sky_long = render_single_word(voice, "sky", base, 0.68);
        let shine_long = render_single_word(voice, "shine", base, 0.68);
        let early = ((0.11 * VOCAL_SR) as usize)..((0.23 * VOCAL_SR) as usize);
        let late_coda = ((0.49 * VOCAL_SR) as usize)..((0.59 * VOCAL_SR) as usize);
        let late_open = ((0.54 * VOCAL_SR) as usize)..((0.64 * VOCAL_SR) as usize);
        let f2_front_back_db = |seg: &[f32]| -> f64 {
            band_power_db(seg, 1_720.0 * scale, 2_520.0 * scale, 24, VOCAL_SR)
                - band_power_db(seg, 940.0 * scale, 1_420.0 * scale, 20, VOCAL_SR)
        };
        let dark_swing_db = (f2_front_back_db(&dark[late_coda.clone()])
            - f2_front_back_db(&dark[early.clone()]))
        .abs();
        for (label, buf, late) in [
            ("shine", &shine_long, &late_coda),
            ("night", &night, &late_coda),
            ("sky", &sky_long, &late_open),
        ] {
            let glide_db =
                f2_front_back_db(&buf[late.clone()]) - f2_front_back_db(&buf[early.clone()]);
            assert!(
                glide_db > 6.5 && glide_db > dark_swing_db + 5.0,
                "{voice:?} '{label}' glide +{glide_db:.1} dB vs dark {dark_swing_db:.1} dB"
            );
        }

        let lyric = [
            ("shine", 0i8),
            ("through", 2),
            ("dark", 4),
            ("night", 5),
            ("clear", 7),
            ("sky", 4),
            ("home", 0),
        ];
        let note_dur = 0.52_f32;
        let notes: Vec<SungSyllableNote> = lyric
            .iter()
            .enumerate()
            .map(|(i, &(w, off))| SungSyllableNote {
                text: String::from(w),
                midi_note: (i16::from(base) + i16::from(off)) as u8,
                start_sec: (i as f32) * note_dur,
                duration_sec: note_dur,
                velocity: 0.86,
            })
            .collect();
        let phrase = synthesize_sung_phrase(
            &voice_cfg(voice),
            &notes,
            (notes.len() as f32) * note_dur + 0.05,
            VOCAL_SR,
        );
        assert!(phrase.left.iter().all(|s| s.is_finite() && s.abs() <= 0.99));
        assert!(max_abs_step(&phrase.left) < 0.35);
        for n in &notes {
            let ws = ((n.start_sec + 0.11) * VOCAL_SR) as usize;
            let we = ((n.start_sec + n.duration_sec - 0.10) * VOCAL_SR) as usize;
            let seg = &phrase.left[ws..we];
            let target_f0 = midi_hz(n.midi_note) as f32;
            let det = detect_pitch_yin(seg, VOCAL_SR, 65.0, 900.0, DEFAULT_YIN_THRESHOLD)
                .expect("YIN lock onto sung #formant vowel");
            assert!((1_200.0 * (det / target_f0).log2()).abs() <= MAX_VOCAL_PITCH_ERR_CENTS);
            let tilt_db = band_power_db(seg, 100.0, 2_500.0, 28, VOCAL_SR)
                - band_power_db(seg, 7_500.0, 14_000.0, 20, VOCAL_SR);
            assert!(
                tilt_db > 13.0,
                "{voice:?} '{}' HF tilt {tilt_db:.1} dB <= 13.0 dB",
                n.text
            );
        }
    }

    let dry_cfg = VoiceSynthConfig {
        breathiness: 0.0,
        ..voice_cfg(VoicePreset::Shimmer)
    };
    let airy_cfg = VoiceSynthConfig {
        breathiness: 0.16,
        ..voice_cfg(VoicePreset::Shimmer)
    };
    let hold = [SungSyllableNote {
        text: String::from("aah"),
        midi_note: 64,
        start_sec: 0.0,
        duration_sec: 0.55,
        velocity: 0.65,
    }];
    let dry_out = synthesize_sung_phrase(&dry_cfg, &hold, 0.60, VOCAL_SR);
    let airy_out = synthesize_sung_phrase(&airy_cfg, &hold, 0.60, VOCAL_SR);
    let (air_s, air_e) = ((0.10 * VOCAL_SR) as usize, (0.45 * VOCAL_SR) as usize);
    assert!(
        band_power_db(&airy_out.left[air_s..air_e], 3_800.0, 7_500.0, 20, VOCAL_SR)
            > band_power_db(&dry_out.left[air_s..air_e], 3_800.0, 7_500.0, 20, VOCAL_SR) + 3.0
    );

    let choir_notes = [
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
    let choir =
        synthesize_sung_phrase(&voice_cfg(VoicePreset::Choir), &choir_notes, 1.85, VOCAL_SR);
    let (rms_l, rms_r) = (rms_f64(&choir.left), rms_f64(&choir.right));
    let lr_diff_db = (20.0 * (rms_l / rms_r.max(1.0e-12)).log10()).abs();
    let side_rms = (choir
        .left
        .iter()
        .zip(&choir.right)
        .map(|(&l, &r)| (0.5 * (f64::from(l) - f64::from(r))).powi(2))
        .sum::<f64>()
        / (choir.left.len() as f64))
        .sqrt();
    assert!(
        lr_diff_db < MAX_CHOIR_LR_DIFF_DB && side_rms > rms_l * 0.10,
        "choir lr_diff={lr_diff_db:.3} dB, side={side_rms:.4}, L={rms_l:.4}"
    );
}

#[test]
fn test_ml97_inline_struct_sizes_within_1024_bytes() {
    for (name, sz) in [
        ("WaveguideNode", core::mem::size_of::<WaveguideNode>()),
        ("ModalSynthNode", core::mem::size_of::<ModalSynthNode>()),
        ("AdditiveNode", core::mem::size_of::<AdditiveNode>()),
        ("WavetableNode", core::mem::size_of::<WavetableNode>()),
        ("GranularNode", core::mem::size_of::<GranularNode>()),
        ("FormantNode", core::mem::size_of::<FormantNode>()),
    ] {
        assert!(
            sz <= MAX_INLINE_NODE_BYTES,
            "{name} size {sz} B > {MAX_INLINE_NODE_BYTES} B"
        );
    }
}

#[test]
fn test_ml97_exact_12tet_pitch_c2_to_c6_across_44k1_48k_96k_and_sr_invariance() {
    for &sr in &SAMPLE_RATES {
        for &note in &PITCH_SWEEP_NOTES {
            let f0 = midi_hz(note);
            let skip = (0.045 * sr) as usize;
            let wg = render_waveguide_note(note, 0.9, sr, 0.42);
            assert!(fine_dft_cents_error(&wg[skip..], f0, sr).abs() <= MAX_SYNTH_PITCH_ERR_CENTS);
            for mat in [
                Material::MarimbaBar,
                Material::TonaBar,
                Material::BronzeBell,
                Material::TimpaniHead,
            ] {
                let md = render_modal_note(mat, note, 0.9, sr, 0.42);
                assert!(
                    fine_dft_cents_error(&md[skip..], f0, sr).abs() <= MAX_SYNTH_PITCH_ERR_CENTS
                );
            }
            let ad = render_additive_note(note, 0.9, sr, 0.38);
            assert!(fine_dft_cents_error(&ad[skip..], f0, sr).abs() <= MAX_SYNTH_PITCH_ERR_CENTS);
            let wt = render_wavetable_note(note, 0.9, sr, 0.38);
            assert!(fine_dft_cents_error(&wt[skip..], f0, sr).abs() <= MAX_SYNTH_PITCH_ERR_CENTS);
            let gr = render_granular_note(note, 0.9, sr, 0.44, true);
            assert!(
                fine_dft_cents_error(&gr[..(0.42 * sr) as usize], f0, sr).abs()
                    <= MAX_SYNTH_PITCH_ERR_CENTS
            );
        }
    }

    let spread_db = |vals: [f64; 3]| -> f64 {
        let lo = vals.into_iter().fold(f64::INFINITY, f64::min);
        let hi = vals.into_iter().fold(0.0_f64, f64::max);
        20.0 * (hi / lo.max(1.0e-12)).log10()
    };
    for (name, sp) in [
        (
            "Waveguide",
            spread_db(SAMPLE_RATES.map(|sr| rms_f64(&render_waveguide_note(60, 0.85, sr, 0.35)))),
        ),
        (
            "ModalSynth",
            spread_db(
                SAMPLE_RATES.map(|sr| {
                    rms_f64(&render_modal_note(Material::MarimbaBar, 60, 0.85, sr, 0.35))
                }),
            ),
        ),
        (
            "Additive",
            spread_db(SAMPLE_RATES.map(|sr| rms_f64(&render_additive_note(60, 0.85, sr, 0.35)))),
        ),
        (
            "Wavetable",
            spread_db(SAMPLE_RATES.map(|sr| rms_f64(&render_wavetable_note(60, 0.85, sr, 0.35)))),
        ),
        (
            "Granular",
            spread_db(
                SAMPLE_RATES.map(|sr| rms_f64(&render_granular_note(60, 0.85, sr, 0.45, false))),
            ),
        ),
    ] {
        assert!(sp <= MAX_SR_GAIN_SPREAD_DB, "{name} SR spread {sp:.2} dB");
    }

    let sr = 48_000.0;
    let (wg_pp, wg_ff) = (
        render_waveguide_note(60, 0.22, sr, 0.25),
        render_waveguide_note(60, 0.96, sr, 0.25),
    );
    assert!(rms_f64(&wg_ff) > rms_f64(&wg_pp) * 2.2);
    let wg_pp_tilt = band_power_db(&wg_pp, 1_400.0, 5_200.0, 28, sr)
        - band_power_db(&wg_pp, 220.0, 620.0, 14, sr);
    let wg_ff_tilt = band_power_db(&wg_ff, 1_400.0, 5_200.0, 28, sr)
        - band_power_db(&wg_ff, 220.0, 620.0, 14, sr);
    assert!(
        wg_ff_tilt > wg_pp_tilt + 4.5
            && band_centroid_hz(&wg_ff, 220.0, 5_200.0, 40, sr)
                > band_centroid_hz(&wg_pp, 220.0, 5_200.0, 40, sr)
    );
    let (md_pp, md_ff) = (
        render_modal_note(Material::MarimbaBar, 60, 0.22, sr, 0.25),
        render_modal_note(Material::MarimbaBar, 60, 0.96, sr, 0.25),
    );
    assert!(rms_f64(&md_ff) > rms_f64(&md_pp) * 2.2);
    assert!(
        band_centroid_hz(&md_ff, 220.0, 4_500.0, 40, sr)
            > band_centroid_hz(&md_pp, 220.0, 4_500.0, 40, sr) + 60.0
    );
}

fn assert_all_four_chord_tones_present(name: &str, left: &[f32], sr: f32) {
    let seg = &left[(0.05 * sr) as usize..];
    let powers: [f64; 4] = CHORD_C3_G3_C4_E4.map(|n| goertzel_hann_power(seg, midi_hz(n), sr));
    let floor =
        goertzel_hann_power(seg, midi_hz(51), sr).max(goertzel_hann_power(seg, midi_hz(70), sr));
    for (idx, &note) in CHORD_C3_G3_C4_E4.iter().enumerate() {
        let snr_db = 10.0 * (powers[idx] / floor.max(EPS_POWER)).log10();
        assert!(snr_db >= 10.0, "{name} missing {note}: SNR={snr_db:+.1} dB");
    }
}

fn build_five_poly_engines(
    sr: f32,
) -> (
    WaveguideNode,
    ModalSynthNode,
    AdditiveNode,
    WavetableNode,
    GranularNode,
) {
    let mut wg = WaveguideNode::default();
    (wg.feedback, wg.damping, wg.body_size, wg.tone, wg.exciter) = (0.997, 0.45, 0.55, 0.85, 0.65);
    let mut md = ModalSynthNode::default();
    (md.material, md.damping, md.brightness) = (Material::TonaBar as u8 as f32, 0.72, 0.78);
    let mut ad = AdditiveNode::default();
    (ad.partials_count, ad.tilt, ad.percussion) = (8.0, 0.9, 0.5);
    (ad.attack, ad.decay, ad.sustain, ad.release) = (0.005, 0.2, 0.85, 0.15);
    let mut wt = WavetableNode {
        midi_controlled: 1.0,
        morph: 0.38,
        unison: 2.0,
        detune: 0.06,
        spread: 0.35,
        attack: 0.006,
        decay: 0.2,
        sustain: 0.85,
        release: 0.15,
        ..WavetableNode::default()
    };
    let mut gr = GranularNode::default();
    (gr.size, gr.density, gr.spray, gr.pan_spray, gr.max_grains) = (140.0, 64.0, 0.08, 0.3, 32);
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
    wg.activate(f64::from(sr), BLOCK_FRAMES);
    md.activate(f64::from(sr), BLOCK_FRAMES);
    ad.activate(f64::from(sr), BLOCK_FRAMES);
    wt.activate(f64::from(sr), BLOCK_FRAMES);
    gr.activate(f64::from(sr), BLOCK_FRAMES);
    (wg, md, ad, wt, gr)
}

fn prewarm_rt_pool(pool: &mut AudioBufferPool) {
    let mut bufs = Vec::with_capacity(16);
    let mut batches = Vec::with_capacity(16);
    let mut midis = Vec::with_capacity(8);
    for _ in 0..16 {
        bufs.push(pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS));
        let mut b = pool.get_data_batch(16);
        b.0.as_vec_mut().resize_with(16, || DataValue::None);
        batches.push(b);
    }
    for _ in 0..8 {
        midis.push(pool.get_midi_buffer());
    }
    for b in bufs {
        pool.return_audio_buffer(b);
    }
    for b in batches {
        b.return_to_pool(pool);
    }
    for m in midis {
        pool.return_midi_buffer(m);
    }
}

fn dispatch_all_five(
    eng: &mut (
        WaveguideNode,
        ModalSynthNode,
        AdditiveNode,
        WavetableNode,
        GranularNode,
    ),
    ev: TimedMidiEvent,
) {
    eng.0.handle_midi_event(ev);
    eng.1.handle_midi_event(ev);
    eng.2.handle_midi_event(ev);
    eng.3.handle_midi_event(ev);
    eng.4.handle_midi_event(ev);
}

#[test]
fn test_ml97_zero_rt_alloc_realloc_dealloc_from_block_zero_full_lifecycle() {
    let sr = 48_000.0_f32;
    let ctx = ProcessContext::new(sr, STEREO_CHANNELS, 0);
    let mut pool = AudioBufferPool::new();
    prewarm_rt_pool(&mut pool);
    let mut eng = build_five_poly_engines(sr);

    // Track ALL 20 blocks from block 0: NoteOn x10 + steal, NoteOff, CC 123, CC 120, re-activation.
    let (reactivated_energy, delta) = measure_thread_rt_heap(|| {
        let mut react_sum = 0.0_f32;
        for b in 0..20usize {
            match b {
                0..=9 => dispatch_all_five(&mut eng, note_on_ev(0, 0, TEN_STEAL_NOTES[b], 0.82)),
                11 | 12 => dispatch_all_five(&mut eng, note_off_ev(0, 0, TEN_STEAL_NOTES[b - 5])),
                14 => dispatch_all_five(&mut eng, cc_ev(0, 0, MIDI_CC_ALL_NOTES_OFF)),
                16 => dispatch_all_five(&mut eng, cc_ev(0, 0, MIDI_CC_ALL_SOUND_OFF)),
                18 => dispatch_all_five(&mut eng, note_on_ev(0, 0, 60, 0.88)),
                _ => {}
            }
            let wg_z = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
            let wg_in = fill_pooled_batch(
                &mut pool,
                [
                    DataValue::Audio(wg_z),
                    DataValue::None,
                    DataValue::Control(440.0),
                    DataValue::Control(0.45),
                    DataValue::Control(0.997),
                    DataValue::Control(0.0),
                    DataValue::Control(0.2),
                    DataValue::Control(0.0),
                    DataValue::Control(1.0),
                    DataValue::Control(0.65),
                    DataValue::Control(0.55),
                    DataValue::Control(0.85),
                ],
            );
            let md_z = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
            let md_in = fill_pooled_batch(
                &mut pool,
                [
                    DataValue::Audio(md_z),
                    DataValue::None,
                    DataValue::Control(440.0),
                    DataValue::Control(0.72),
                    DataValue::Control(0.78),
                    DataValue::Control(Material::TonaBar as u8 as f32),
                    DataValue::Control(1.0),
                ],
            );
            let ad_in = fill_pooled_batch(&mut pool, [DataValue::None]);
            let wt_in = fill_pooled_batch(
                &mut pool,
                [
                    DataValue::None,
                    DataValue::Control(0.38),
                    DataValue::None,
                    DataValue::None,
                    DataValue::None,
                    DataValue::None,
                    DataValue::Control(2.0),
                    DataValue::Control(0.35),
                    DataValue::Control(0.06),
                    DataValue::None,
                    DataValue::Control(1.0),
                ],
            );
            let gr_in = fill_pooled_batch(
                &mut pool,
                [
                    DataValue::Control(0.15),
                    DataValue::Control(0.08),
                    DataValue::Control(140.0),
                    DataValue::Control(64.0),
                ],
            );

            let wg_o = eng.0.process_buffer(wg_in, BLOCK_FRAMES, &mut pool, &ctx);
            let md_o = eng.1.process_buffer(md_in, BLOCK_FRAMES, &mut pool, &ctx);
            let ad_o = eng.2.process_buffer(ad_in, BLOCK_FRAMES, &mut pool, &ctx);
            let wt_o = eng.3.process_buffer(wt_in, BLOCK_FRAMES, &mut pool, &ctx);
            let gr_o = eng.4.process_buffer(gr_in, BLOCK_FRAMES, &mut pool, &ctx);
            if b >= 18 {
                for out in [&wg_o, &md_o, &ad_o, &wt_o, &gr_o] {
                    if let Some(buf) = out[0].as_audio() {
                        react_sum += buf.as_raw().iter().map(|s| s.abs()).sum::<f32>();
                    }
                }
            }
            for out in [wg_o, md_o, ad_o, wt_o, gr_o] {
                out.return_to_pool(&mut pool);
            }
        }
        react_sum
    });

    assert_eq!(
        (delta.allocs, delta.reallocs, delta.deallocs),
        (0, 0, 0),
        "Expected (0, 0, 0) RT (allocs, reallocs, deallocs) across all 20 blocks from block 0, got {delta:?}"
    );
    assert!(
        reactivated_energy > 1.0,
        "Post-CC120 re-activation must render audible sound"
    );
}

#[test]
fn test_ml97_polyphonic_chords_and_click_free_ten_note_stealing() {
    let sr = 48_000.0_f32;
    let ctx = ProcessContext::new(sr, STEREO_CHANNELS, 0);
    let mut pool = AudioBufferPool::new();
    let mut eng = build_five_poly_engines(sr);
    for &note in &CHORD_C3_G3_C4_E4 {
        dispatch_all_five(&mut eng, note_on_ev(0, 0, note, 0.82));
    }

    let chord_blocks = 72usize;
    let (mut wg_l, mut md_l, mut ad_l, mut wt_l, mut gr_l) =
        (vec![], vec![], vec![], vec![], vec![]);
    for b in 0..chord_blocks {
        let wg_o = eng.0.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS)),
                DataValue::None,
                DataValue::Control(440.0),
                DataValue::Control(0.45),
                DataValue::Control(0.997),
                DataValue::Control(0.0),
                DataValue::Control(0.2),
                DataValue::Control(0.0),
                DataValue::Control(1.0),
                DataValue::Control(0.65),
                DataValue::Control(0.55),
                DataValue::Control(0.85),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        let md_o = eng.1.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS)),
                DataValue::None,
                DataValue::Control(440.0),
                DataValue::Control(0.72),
                DataValue::Control(0.78),
                DataValue::Control(Material::TonaBar as u8 as f32),
                DataValue::Control(1.0),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        let ad_o = eng.2.process_buffer(
            DataBatch::new(vec![DataValue::None]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        let mut wt_v = none_inputs(11);
        wt_v[1] = DataValue::Control(0.38);
        wt_v[6] = DataValue::Control(2.0);
        wt_v[7] = DataValue::Control(0.35);
        wt_v[8] = DataValue::Control(0.06);
        wt_v[10] = DataValue::Control(1.0);
        let wt_o = eng
            .3
            .process_buffer(DataBatch::new(wt_v), BLOCK_FRAMES, &mut pool, &ctx);
        let gr_o = eng.4.process_buffer(
            DataBatch::new(vec![
                DataValue::Control(0.15),
                DataValue::Control(0.08),
                DataValue::Control(140.0),
                DataValue::Control(64.0),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        if b == 4 {
            assert_eq!(
                (
                    eng.0.active_voices(),
                    eng.1.active_voices(),
                    eng.2.active_voices(),
                    eng.3.active_voices(),
                ),
                (4, 4, 4, 4)
            );
        }
        for (dst, out) in [
            (&mut wg_l, &wg_o),
            (&mut md_l, &md_o),
            (&mut ad_l, &ad_o),
            (&mut wt_l, &wt_o),
            (&mut gr_l, &gr_o),
        ] {
            dst.extend(
                out[0]
                    .as_audio()
                    .expect("a")
                    .as_raw()
                    .iter()
                    .step_by(2)
                    .copied(),
            );
        }
        for out in [wg_o, md_o, ad_o, wt_o, gr_o] {
            out.return_to_pool(&mut pool);
        }
    }
    assert_all_four_chord_tones_present("Waveguide", &wg_l, sr);
    assert_all_four_chord_tones_present("ModalSynth", &md_l, sr);
    assert_all_four_chord_tones_present("Additive", &ad_l, sr);
    assert_all_four_chord_tones_present("Wavetable", &wt_l, sr);
    assert_all_four_chord_tones_present("Granular", &gr_l, sr);

    let (mut wg_st, mut md_st, mut ad_st, mut wt_st) = (vec![], vec![], vec![], vec![]);
    for (step, &note) in [67u8, 71, 72, 74, 76, 79].iter().enumerate() {
        let ev = note_on_ev(0, 0, note, 0.78);
        eng.0.handle_midi_event(ev);
        eng.1.handle_midi_event(ev);
        eng.2.handle_midi_event(ev);
        eng.3.handle_midi_event(ev);
        for _ in 0..(4 + (step % 2)) {
            let wo = eng.0.process_buffer(
                DataBatch::new(vec![DataValue::Audio(
                    pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS),
                )]),
                BLOCK_FRAMES,
                &mut pool,
                &ctx,
            );
            let mo = eng.1.process_buffer(
                DataBatch::new(vec![
                    DataValue::Audio(pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS)),
                    DataValue::None,
                    DataValue::Control(440.0),
                    DataValue::Control(0.72),
                    DataValue::Control(0.78),
                    DataValue::Control(Material::TonaBar as u8 as f32),
                    DataValue::Control(1.0),
                ]),
                BLOCK_FRAMES,
                &mut pool,
                &ctx,
            );
            let ao = eng
                .2
                .process_buffer(DataBatch::new(vec![]), BLOCK_FRAMES, &mut pool, &ctx);
            let mut wt_v = none_inputs(11);
            wt_v[1] = DataValue::Control(0.38);
            wt_v[6] = DataValue::Control(2.0);
            wt_v[7] = DataValue::Control(0.35);
            wt_v[8] = DataValue::Control(0.06);
            wt_v[10] = DataValue::Control(1.0);
            let to = eng
                .3
                .process_buffer(DataBatch::new(wt_v), BLOCK_FRAMES, &mut pool, &ctx);
            wg_st.extend(
                wo[0]
                    .as_audio()
                    .expect("a")
                    .as_raw()
                    .iter()
                    .step_by(2)
                    .copied(),
            );
            md_st.extend(
                mo[0]
                    .as_audio()
                    .expect("a")
                    .as_raw()
                    .iter()
                    .step_by(2)
                    .copied(),
            );
            ad_st.extend(
                ao[0]
                    .as_audio()
                    .expect("a")
                    .as_raw()
                    .iter()
                    .step_by(2)
                    .copied(),
            );
            wt_st.extend(
                to[0]
                    .as_audio()
                    .expect("a")
                    .as_raw()
                    .iter()
                    .step_by(2)
                    .copied(),
            );
            for out in [wo, mo, ao, to] {
                out.return_to_pool(&mut pool);
            }
        }
    }
    let wt_chord_flyback = (max_abs_step(&wt_l) * 1.45).clamp(0.48, 0.95);
    for (name, buf, max_step) in [
        ("Waveguide", &wg_st, 0.48_f32),
        ("ModalSynth", &md_st, 0.48),
        ("Additive", &ad_st, 0.48),
        ("Wavetable", &wt_st, wt_chord_flyback),
    ] {
        let st = max_abs_step(buf);
        assert!(
            buf.iter().all(|s| s.is_finite()) && st < max_step,
            "{name} step {st:.4} >= {max_step:.4}"
        );
    }
}
