//! `ML.103` `Gate R` Comprehensive Integration & Regression Suite:
//! 1. Zero-RT-Alloc Closure (`Gate 6`): `FmSynthNode` `voices` change, `FlangerNode` 48k/96k cold start,
//!    `ModalSynthNode` cold start + 8-note chord (`<= 1,024 B` inline size), and `160`-event MIDI bursts.
//! 2. `FormantNode` `NaN`/`Inf` immunity + non-finite `set_parameter` rejection across 6 modules/states.
//! 3. Orthogonal Stereo Unison Phase Balance in `PolySynth` (`|L_rms - R_rms| <= 1.2 dB`, `corr >= 0.35`).
//! 4. Live polyphonic `WaveguideNode` smoothing, `"KarplusStrong"`/`"karplus"` aliases, `"brightness"`/`"decay"`
//!    params, SR-invariance, click-free parameter sweeps (`Wavetable`, `FmSynth`, `ModalSynth`, `Granular`,
//!    `Phaser`), exact `0.0` Gaussian grain boundaries, and `PolySynth` SR-invariant DC blocker.

#![cfg(all(feature = "all_modules", feature = "std"))]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::Arc,
};

use tonband::{
    buffer_pool::{AudioBufferPool, PooledBuffer, TEST_MUTEX, set_allow_pool_expansion},
    data_model::{NodeState, NoteEvent, sequencer::PATTERNS_PER_TRACK},
    events::{MidiEvent, TimedMidiEvent},
    graph::{
        AudioBuffer, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext, Transport,
        context::MAX_NODE_PARAMS,
    },
    modules::{
        additive::AdditiveNode,
        compressor::CompressorState,
        flanger::FlangerNode,
        fm::FmSynthNode,
        formant::{FormantNode, FormantSvfCoeffs},
        granular::{GrainEnvelope, GranularNode},
        modal_synth::{Material, ModalSynthNode},
        phaser::{PhaserNode, PhaserState},
        poly_synth::{PolySynthNode, PolySynthPatch},
        registry::ModuleRegistry,
        resonator::ResonatorNode,
        sequencer::SequencerNode,
        waveguide::WaveguideNode,
        wavetable::WavetableNode,
    },
};

const SR_44K1: f32 = 44_100.0;
const SR_48K: f32 = 48_000.0;
const SR_96K: f32 = 96_000.0;
const SR_192K: f32 = 192_000.0;
const BLOCK_256: usize = 256;
const BLOCK_128: usize = 128;
const MONO_CH: usize = 1;
const STEREO_CH: usize = 2;
const QUAD_CH: usize = 4;
const MAX_INLINE_NODE_BYTES: usize = 1_024;
const MIDI_BURST_EVENTS: usize = 160;
const NOTE_C4: u8 = 60;
const F0_A3_HZ: f32 = 220.0;
const F0_C4_HZ: f32 = 261.625_55;
const AMP_DB_SCALE: f64 = 20.0;
const POWER_FLOOR_F64: f64 = 1.0e-24;
const MAX_UNISON_LR_DIFF_DB: f64 = 1.2;
const MIN_UNISON_CORR: f64 = 0.35;
const MIN_FLANGER_CORR: f64 = 0.45;
const MIN_FLANGER_SIDE_MID: f64 = 0.08;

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

static TLS_SKIPS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[inline]
fn update_thread_alloc(op: impl FnOnce(&mut ThreadAllocState)) {
    match RT_THREAD_ALLOC.try_with(|cell| {
        let mut st = cell.get();
        op(&mut st);
        cell.set(st);
    }) {
        Ok(()) => {}
        Err(_err) => {
            TLS_SKIPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

// SAFETY: Forwards all heap operations unchanged to `std::alloc::System`, mutating only a zero-alloc thread-local `Cell`.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        update_thread_alloc(|st| {
            if st.tracking {
                st.counts.allocs += 1;
            }
        });
        // SAFETY: Forwarded unchanged to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        update_thread_alloc(|st| {
            if st.tracking {
                st.counts.deallocs += 1;
            }
        });
        // SAFETY: Forwarded unchanged to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        update_thread_alloc(|st| {
            if st.tracking {
                st.counts.reallocs += 1;
            }
        });
        // SAFETY: Forwarded unchanged to `System::realloc`.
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

fn prewarm_pool(pool: &mut AudioBufferPool, frames: usize, channels: usize) {
    let mut bufs = Vec::with_capacity(144);
    let mut batches = Vec::with_capacity(16);
    let mut midis = Vec::with_capacity(32);
    for _ in 0..16 {
        bufs.push(pool.get_audio_buffer_zeroed(frames, channels));
        for _ in 0..8 {
            bufs.push(pool.get_audio_buffer_zeroed(frames, MONO_CH));
        }
        let mut b = pool.get_data_batch(96);
        b.0.as_vec_mut().resize_with(96, || DataValue::None);
        batches.push(b);
    }
    for _ in 0..32 {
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

fn fill_pooled_batch(
    pool: &mut AudioBufferPool,
    slots: impl IntoIterator<Item = DataValue>,
) -> DataBatch {
    let mut batch = pool.get_data_batch(96);
    let vec = batch.0.as_vec_mut();
    vec.clear();
    vec.extend(slots);
    batch
}

#[must_use]
const fn note_on(timing: u32, channel: u8, note: u8, velocity: f32) -> TimedMidiEvent {
    TimedMidiEvent {
        timing,
        event: MidiEvent::NoteOn {
            channel,
            note,
            velocity,
        },
    }
}

#[must_use]
const fn note_off(timing: u32, channel: u8, note: u8) -> TimedMidiEvent {
    TimedMidiEvent {
        timing,
        event: MidiEvent::NoteOff {
            channel,
            note,
            velocity: 0.0,
        },
    }
}

#[must_use]
fn build_c4_sine_sample(sr: f32, seconds: f32) -> Arc<Vec<f32>> {
    let len = (sr * seconds) as usize;
    let buf: Vec<f32> = (0..len)
        .map(|i| 0.5 * (core::f32::consts::TAU * F0_C4_HZ * (i as f32) / sr).sin())
        .collect();
    Arc::new(buf)
}

#[must_use]
fn rms_f64(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sq / (samples.len() as f64)).sqrt()
}

#[must_use]
fn max_abs_step(samples: &[f32]) -> f32 {
    samples
        .windows(2)
        .fold(0.0_f32, |m, w| m.max((w[1] - w[0]).abs()))
}

#[must_use]
fn stereo_lr_diff_width_and_corr(left: &[f32], right: &[f32]) -> (f64, f64, f64) {
    let (mut l_sq, mut r_sq, mut mid_sq, mut side_sq, mut dot) = (0.0_f64, 0.0, 0.0, 0.0, 0.0);
    for (&l, &r) in left.iter().zip(right) {
        assert!(l.is_finite() && r.is_finite());
        let (lf, rf) = (f64::from(l), f64::from(r));
        let (mid, side) = (f64::midpoint(lf, rf), 0.5 * (lf - rf));
        l_sq += lf * lf;
        r_sq += rf * rf;
        mid_sq += mid * mid;
        side_sq += side * side;
        dot += lf * rf;
    }
    let l_rms = (l_sq / (left.len().max(1) as f64)).sqrt();
    let r_rms = (r_sq / (right.len().max(1) as f64)).sqrt();
    let lr_diff_db = (AMP_DB_SCALE * (l_rms / r_rms.max(POWER_FLOOR_F64)).log10()).abs();
    let side_mid = (side_sq / mid_sq.max(POWER_FLOOR_F64)).sqrt();
    let corr = dot / (l_sq * r_sq).sqrt().max(POWER_FLOOR_F64);
    (lr_diff_db, side_mid, corr)
}

#[test]
fn ml103_gate6_zero_rt_alloc_fm_voices_flanger_cold_and_modal_cold() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    for (name, sz) in [
        ("ModalSynthNode", core::mem::size_of::<ModalSynthNode>()),
        ("AdditiveNode", core::mem::size_of::<AdditiveNode>()),
        ("GranularNode", core::mem::size_of::<GranularNode>()),
        ("WavetableNode", core::mem::size_of::<WavetableNode>()),
        ("WaveguideNode", core::mem::size_of::<WaveguideNode>()),
        ("ResonatorNode", core::mem::size_of::<ResonatorNode>()),
    ] {
        assert!(sz <= MAX_INLINE_NODE_BYTES, "{name} size {sz} B > 1024 B");
    }

    let mut pool = AudioBufferPool::new();
    prewarm_pool(&mut pool, BLOCK_256, STEREO_CH);
    let ctx_48 = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);
    let ctx_96 = ProcessContext::new(SR_96K, STEREO_CH, u64::MAX);

    let mut fm = FmSynthNode::new(4);
    fm.activate(f64::from(SR_48K), BLOCK_256);
    fm.cross_mod_depth = 0.25;
    let (mut fl_48, mut fl_96) = (FlangerNode::new(), FlangerNode::new());
    let mut md_cold = ModalSynthNode::default();

    let (energy, delta) = measure_thread_rt_heap(|| {
        let mut acc = 0.0_f32;
        for n in [48_u8, 52, 55, 59] {
            fm.handle_midi_event(note_on(0, 0, n, 0.85));
        }
        let b1 = fm.create_input_batch(&mut pool);
        fm.process_buffer(b1, BLOCK_256, &mut pool, &ctx_48)
            .return_to_pool(&mut pool);

        fm.set_parameter("voices", DataValue::Control(16.0));
        fm.set_parameter("polyphony", DataValue::Control(32.0));
        for n in 60_u8..72 {
            fm.handle_midi_event(note_on(0, 0, n, 0.80));
        }
        let b2 = fm.create_input_batch(&mut pool);
        let o2 = fm.process_buffer(b2, BLOCK_256, &mut pool, &ctx_48);
        acc += o2[0].as_audio().expect("fm").as_raw()[0].abs();
        o2.return_to_pool(&mut pool);

        fm.set_parameter("max_voices", DataValue::Control(2.0));
        let b3 = fm.create_input_batch(&mut pool);
        fm.process_buffer(b3, BLOCK_256, &mut pool, &ctx_48)
            .return_to_pool(&mut pool);

        for (fl, ctx) in [(&mut fl_48, &ctx_48), (&mut fl_96, &ctx_96)] {
            let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_256, STEREO_CH);
            in_buf.as_raw_mut().fill(0.25);
            let batch = fill_pooled_batch(
                &mut pool,
                [
                    DataValue::Audio(in_buf),
                    DataValue::Control(0.6),
                    DataValue::Control(0.6),
                    DataValue::Control(0.5),
                    DataValue::Control(0.5),
                ],
            );
            let out = fl.process_buffer(batch, BLOCK_256, &mut pool, ctx);
            acc += out[0].as_audio().expect("fl").as_raw()[10].abs();
            out.return_to_pool(&mut pool);
        }

        for n in [48_u8, 52, 55, 59, 60, 64, 67, 71] {
            md_cold.handle_midi_event(note_on(0, 0, n, 0.85));
        }
        for _ in 0..3 {
            let md_z = pool.get_audio_buffer_zeroed(BLOCK_256, STEREO_CH);
            let md_in = fill_pooled_batch(
                &mut pool,
                [
                    DataValue::Audio(md_z),
                    DataValue::None,
                    DataValue::Control(440.0),
                    DataValue::Control(0.65),
                    DataValue::Control(0.75),
                    DataValue::Control(Material::TonaBar as u8 as f32),
                    DataValue::Control(1.0),
                ],
            );
            let md_o = md_cold.process_buffer(md_in, BLOCK_256, &mut pool, &ctx_48);
            acc += md_o[0].as_audio().expect("md").as_raw()[8].abs();
            md_o.return_to_pool(&mut pool);
        }
        acc
    });
    set_allow_pool_expansion(false);
    assert_eq!(delta, RtHeapDelta::default(), "RT heap ops: {delta:?}");
    assert!(energy > 0.0);
}

#[test]
fn ml103_gate6_midi_bursts_over_100_events() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    prewarm_pool(&mut pool, BLOCK_256, STEREO_CH);
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);

    let mut md = ModalSynthNode::default();
    let mut ad = AdditiveNode::default();
    let mut wt = WavetableNode {
        midi_controlled: 1.0,
        ..WavetableNode::default()
    };
    let mut gr = GranularNode::default();
    gr.handle_message(GraphMessage::LoadSample {
        note: NOTE_C4,
        data: build_c4_sine_sample(SR_48K, 0.5),
        sample_rate: Some(SR_48K),
        channels: Some(MONO_CH),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    md.activate(f64::from(SR_48K), BLOCK_256);
    ad.activate(f64::from(SR_48K), BLOCK_256);
    wt.activate(f64::from(SR_48K), BLOCK_256);
    gr.activate(f64::from(SR_48K), BLOCK_256);

    let ((), burst_delta) = measure_thread_rt_heap(|| {
        for idx in 0..MIDI_BURST_EVENTS {
            let timing = ((idx * 3) % BLOCK_256) as u32;
            let note = 48 + ((idx % 24) as u8);
            let ev = if idx % 2 == 0 {
                note_on(timing, 0, note, 0.78)
            } else {
                note_off(timing, 0, note)
            };
            md.handle_midi_event(ev);
            ad.handle_midi_event(ev);
            gr.handle_midi_event(ev);
            wt.handle_midi_event(ev);
        }
        let md_z = pool.get_audio_buffer_zeroed(BLOCK_256, STEREO_CH);
        let md_in = fill_pooled_batch(&mut pool, [DataValue::Audio(md_z)]);
        let ad_in = fill_pooled_batch(&mut pool, [DataValue::None]);
        let gr_in = fill_pooled_batch(
            &mut pool,
            [
                DataValue::Control(0.1),
                DataValue::Control(0.05),
                DataValue::Control(90.0),
                DataValue::Control(48.0),
            ],
        );
        let wt_in = fill_pooled_batch(
            &mut pool,
            [
                DataValue::None,
                DataValue::Control(0.35),
                DataValue::None,
                DataValue::None,
                DataValue::None,
                DataValue::None,
                DataValue::Control(1.0),
                DataValue::Control(0.0),
                DataValue::Control(0.0),
                DataValue::None,
                DataValue::Control(1.0),
            ],
        );
        md.process_buffer(md_in, BLOCK_256, &mut pool, &ctx)
            .return_to_pool(&mut pool);
        ad.process_buffer(ad_in, BLOCK_256, &mut pool, &ctx)
            .return_to_pool(&mut pool);
        gr.process_buffer(gr_in, BLOCK_256, &mut pool, &ctx)
            .return_to_pool(&mut pool);
        wt.process_buffer(wt_in, BLOCK_256, &mut pool, &ctx)
            .return_to_pool(&mut pool);
    });
    set_allow_pool_expansion(false);
    assert_eq!(
        burst_delta,
        RtHeapDelta::default(),
        "160-event MIDI burst reallocated on RT thread: {burst_delta:?}"
    );
}

#[test]
fn ml103_flanger_stereo_quadrature_width_and_mono_safety() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);
    let mut flanger = FlangerNode::new();
    let (mut fl_l, mut fl_r) = (Vec::new(), Vec::new());

    for blk in 0..48_usize {
        let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_256, STEREO_CH);
        for (i, pair) in in_buf
            .as_raw_mut()
            .as_chunks_mut::<STEREO_CH>()
            .0
            .iter_mut()
            .enumerate()
        {
            let t = ((blk * BLOCK_256 + i) as f32) / SR_48K;
            let saw = (2.0 * (t * F0_A3_HZ).fract() - 1.0) * 0.35;
            *pair = [saw, saw];
        }
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.6),
            DataValue::Control(0.6),
            DataValue::Control(0.55),
            DataValue::Control(0.5),
        ]);
        let out = flanger.process_buffer(batch, BLOCK_256, &mut pool, &ctx);
        if blk >= 8 {
            for &[l, r] in out[0]
                .as_audio()
                .expect("fl")
                .as_raw()
                .as_chunks::<STEREO_CH>()
                .0
            {
                fl_l.push(l);
                fl_r.push(r);
            }
        }
        out.return_to_pool(&mut pool);
    }
    set_allow_pool_expansion(false);

    let (_, fl_side_mid, fl_corr) = stereo_lr_diff_width_and_corr(&fl_l, &fl_r);
    assert!(
        fl_side_mid >= MIN_FLANGER_SIDE_MID && fl_corr >= MIN_FLANGER_CORR,
        "Flanger stereo width/mono-safety failed: Side/Mid={fl_side_mid:.3}, corr={fl_corr:.3}"
    );
}

#[test]
fn ml103_formant_nan_inf_input_and_corrupted_state_immunity() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);

    let mut formant = FormantNode::default();
    let coeffs = FormantSvfCoeffs::bandpass(SR_48K, 730.0, 10.0);
    formant.states[0][0].ic1eq = f32::NAN;
    let first_y = formant.states[0][0].process(0.4, &coeffs);
    assert!(
        first_y.is_finite() && first_y == 0.0,
        "Corrupted FormantSvfState must reset and return 0.0, got {first_y}"
    );

    for &res in &[0.0_f32, 0.5, 1.0] {
        let mut node = FormantNode::default();
        let mut bad_buf = pool.get_audio_buffer_zeroed(BLOCK_128, STEREO_CH);
        for (i, s) in bad_buf.as_raw_mut().iter_mut().enumerate() {
            *s = match i % 4 {
                0 => f32::NAN,
                1 => f32::INFINITY,
                2 => f32::NEG_INFINITY,
                _ => 0.35,
            };
        }
        let out_bad = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(bad_buf),
                DataValue::Control(0.25),
                DataValue::Control(res),
            ]),
            BLOCK_128,
            &mut pool,
            &ctx,
        );
        assert!(
            out_bad[0]
                .as_audio()
                .expect("formant")
                .as_raw()
                .iter()
                .all(|s| s.is_finite()),
            "FormantNode leaked NaN/Inf at resonance={res}"
        );
        out_bad.return_to_pool(&mut pool);

        let mut clean = pool.get_audio_buffer_zeroed(BLOCK_128, STEREO_CH);
        for (i, s) in clean.as_raw_mut().iter_mut().enumerate() {
            *s = 0.3 * ((i as f32) * 0.09).sin();
        }
        let out_clean = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(clean),
                DataValue::Control(0.25),
                DataValue::Control(res),
            ]),
            BLOCK_128,
            &mut pool,
            &ctx,
        );
        let raw_clean = out_clean[0].as_audio().expect("formant").as_raw();
        assert!(raw_clean.iter().all(|s| s.is_finite()) && rms_f64(raw_clean) > 0.01);
        out_clean.return_to_pool(&mut pool);
    }
    set_allow_pool_expansion(false);
}

#[test]
fn ml103_six_modules_non_finite_set_parameter_rejection() {
    let mut fm = FmSynthNode::new(4);
    let mut wg = WaveguideNode::default();
    let mut md = ModalSynthNode::default();
    let mut res = ResonatorNode::default();
    let mut ph_state = PhaserState::default();
    let mut comp_state = CompressorState::default();

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for p in "gain,cutoff,resonance,fm_depth,feedback,voices,glide,pitch".split(',') {
            fm.set_parameter(p, DataValue::Control(bad));
        }
        for p in "freq,gain,pitch,exciter,body_size,fdbk,tone,damp,brightness,decay".split(',') {
            wg.set_parameter(p, DataValue::Control(bad));
        }
        for p in "gain,num_modes,pitch,decay,bright,material".split(',') {
            md.set_parameter(p, DataValue::Control(bad));
        }
        for p in "freq,pitch,decay,damp,bright,material,stiffness,coupling".split(',') {
            res.set_parameter(p, DataValue::Control(bad));
        }
        for p in "rate,depth,feedback,stages,mix".split(',') {
            NodeState::set_parameter(&mut ph_state, p, DataValue::Control(bad));
        }
        for p in "thresh,ratio,attack,release,makeup,knee,sc_hpf_hz,range".split(',') {
            NodeState::set_parameter(&mut comp_state, p, DataValue::Control(bad));
        }
    }

    assert!(fm.cutoff.is_finite() && fm.fm_depth.is_finite() && fm.feedback.is_finite());
    assert!(wg.freq.is_finite() && wg.gain.is_finite() && wg.feedback.is_finite());
    assert!(md.freq.is_finite() && md.gain.is_finite() && md.damping.is_finite());
    assert!(res.freq.is_finite() && res.decay.is_finite() && res.damping.is_finite());
    assert!(ph_state.rate.is_finite() && ph_state.depth.is_finite() && ph_state.mix.is_finite());
    assert!(
        comp_state.threshold_db.is_finite()
            && comp_state.ratio.is_finite()
            && comp_state.sc_hpf_hz.is_finite()
            && comp_state.range_db.is_finite()
    );
}

#[test]
fn ml103_polysynth_orthogonal_stereo_unison_lr_balance_and_width() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);

    for &unison in &[0.25_f32, 0.35, 0.42, 0.70, 1.0] {
        let mut node = PolySynthNode::new(8);
        node.activate_impl(f64::from(SR_48K), BLOCK_256);
        node.set_parameter_impl("waveform", DataValue::Control(PolySynthPatch::Saw.to_f32()));
        node.set_parameter_impl("cutoff", DataValue::Control(6_500.0));
        node.set_parameter_impl("resonance", DataValue::Control(0.22));
        node.set_parameter_impl("attack", DataValue::Control(0.002));
        node.set_parameter_impl("sustain", DataValue::Control(1.0));
        node.set_parameter_impl("keyboard_pan", DataValue::Control(0.0));
        node.set_parameter_impl("pan", DataValue::Control(0.0));
        node.set_parameter_impl("unison", DataValue::Control(unison));
        node.set_parameter_impl("spread", DataValue::Control(1.0));
        node.handle_midi_event_impl(note_on(0, 0, NOTE_C4, 0.90));

        let blocks_2s = (2.0 * SR_48K / (BLOCK_256 as f32)).ceil() as usize;
        let samples_1s = SR_48K as usize;
        let samples_2s = 2 * samples_1s;
        let mut left = Vec::with_capacity(blocks_2s * BLOCK_256);
        let mut right = Vec::with_capacity(blocks_2s * BLOCK_256);
        for _ in 0..blocks_2s {
            let batch = node.create_input_batch(&mut pool);
            let out = node.process_buffer(batch, BLOCK_256, &mut pool, &ctx);
            for &[l, r] in out[0]
                .as_audio()
                .expect("poly")
                .as_raw()
                .as_chunks::<STEREO_CH>()
                .0
            {
                left.push(l);
                right.push(r);
            }
            out.return_to_pool(&mut pool);
        }

        let skip = 4 * BLOCK_256;
        let (diff_1s_db, width_1s, corr_1s) =
            stereo_lr_diff_width_and_corr(&left[skip..samples_1s], &right[skip..samples_1s]);
        let (diff_2s_db, width_2s, corr_2s) =
            stereo_lr_diff_width_and_corr(&left[skip..samples_2s], &right[skip..samples_2s]);

        assert!(
            diff_1s_db <= MAX_UNISON_LR_DIFF_DB && diff_2s_db <= MAX_UNISON_LR_DIFF_DB,
            "PolySynth #saw C4 unison={unison} L/R imbalance > {MAX_UNISON_LR_DIFF_DB} dB: 1s={diff_1s_db:.2} dB, 2s={diff_2s_db:.2} dB"
        );
        assert!(
            width_1s >= 0.14
                && width_2s >= 0.14
                && corr_1s >= MIN_UNISON_CORR
                && corr_2s >= MIN_UNISON_CORR,
            "PolySynth #saw unison={unison} width/corr: w1={width_1s:.3}, w2={width_2s:.3}, c1={corr_1s:.3}, c2={corr_2s:.3}"
        );
    }
    set_allow_pool_expansion(false);
}

#[test]
fn ml103_waveguide_karplus_alias_poly_smoothing_and_sr_invariance() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let reg = ModuleRegistry::default();
    for alias in ["KarplusStrong", "karplus_strong", "karplus"] {
        assert_eq!(reg.resolve_canonical_name(alias), Some("Waveguide"));
        assert!(reg.create_node(alias).is_some());
    }

    let mut wg = WaveguideNode::default();
    wg.set_parameter("brightness", DataValue::Control(0.84));
    wg.set_parameter("decay", DataValue::Control(0.994));
    assert!((wg.tone - 0.84).abs() < 1.0e-5 && (wg.feedback - 0.994).abs() < 1.0e-5);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);
    wg.activate(f64::from(SR_48K), BLOCK_128);
    for n in [48_u8, 55, 60, 64] {
        wg.handle_midi_event(note_on(0, 0, n, 0.88));
    }
    let mut chord_l = Vec::new();
    for blk in 0..10_usize {
        let (damp, fb, pick, stiff) = if blk < 5 {
            (0.10, 0.998, 0.12, 0.0)
        } else {
            wg.set_parameter("gain", DataValue::Control(0.05));
            (0.92, 0.82, 0.48, 0.65)
        };
        let batch = DataBatch::new(vec![
            DataValue::Audio(pool.get_audio_buffer_zeroed(BLOCK_128, STEREO_CH)),
            DataValue::None,
            DataValue::Control(440.0),
            DataValue::Control(damp),
            DataValue::Control(fb),
            DataValue::Control(stiff),
            DataValue::Control(pick),
            DataValue::Control(0.35),
            DataValue::Control(1.0),
            DataValue::Control(0.75),
            DataValue::Control(0.5),
            DataValue::Control(0.85),
        ]);
        let out = wg.process_buffer(batch, BLOCK_128, &mut pool, &ctx);
        for &[l, _] in out[0]
            .as_audio()
            .expect("wg")
            .as_raw()
            .as_chunks::<STEREO_CH>()
            .0
        {
            chord_l.push(l);
        }
        out.return_to_pool(&mut pool);
    }
    let boundary = 5 * BLOCK_128;
    let boundary_jump = (chord_l[boundary] - chord_l[boundary - 1]).abs();
    assert!(
        boundary_jump < 0.08,
        "Waveguide polyphonic parameter/gain jump clicked: {boundary_jump:.4}"
    );

    let render_tension = |sr: f32, pool: &mut AudioBufferPool| -> f64 {
        let mut w = WaveguideNode::default();
        w.activate(f64::from(sr), BLOCK_256);
        let c = ProcessContext::new(sr, MONO_CH, u64::MAX);
        w.handle_midi_event(note_on(0, 0, NOTE_C4, 0.92));
        let blocks = ((0.35 * sr) / (BLOCK_256 as f32)).ceil() as usize;
        let mut pcm = Vec::with_capacity(blocks * BLOCK_256);
        for _ in 0..blocks {
            let b = DataBatch::new(vec![
                DataValue::Audio(pool.get_audio_buffer_zeroed(BLOCK_256, MONO_CH)),
                DataValue::None,
                DataValue::Control(F0_C4_HZ),
                DataValue::Control(0.35),
                DataValue::Control(0.996),
                DataValue::Control(0.0),
                DataValue::Control(0.22),
                DataValue::Control(0.85),
                DataValue::Control(1.0),
                DataValue::Control(0.80),
                DataValue::Control(0.50),
                DataValue::Control(0.85),
            ]);
            let o = w.process_buffer(b, BLOCK_256, pool, &c);
            pcm.extend_from_slice(o[0].as_audio().expect("wg").as_raw());
            o.return_to_pool(pool);
        }
        rms_f64(&pcm[..(0.30 * sr) as usize])
    };
    let sr_diff_db = (AMP_DB_SCALE
        * (render_tension(SR_96K, &mut pool)
            / render_tension(SR_44K1, &mut pool).max(POWER_FLOOR_F64))
        .log10())
    .abs();
    set_allow_pool_expansion(false);
    assert!(
        sr_diff_db <= 1.6,
        "Waveguide tension SR spread: {sr_diff_db:.2} dB"
    );
}

#[test]
fn ml103_wavetable_fm_and_modal_parameter_smoothers_click_free() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx_mono = ProcessContext::new(SR_48K, MONO_CH, u64::MAX);
    let ctx_st = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);

    let mut wt = WavetableNode::default();
    wt.activate(f64::from(SR_48K), BLOCK_128);
    let mut wt_pcm = Vec::new();
    for blk in 0..8_usize {
        let morph = if blk < 5 { 0.0 } else { 0.95 };
        if blk == 2 {
            wt.set_parameter("gain", DataValue::Control(0.05));
        } else if blk == 3 {
            wt.set_parameter("gain", DataValue::Control(1.0));
        }
        let o = wt.process_buffer(
            DataBatch::new(vec![
                DataValue::Control(F0_A3_HZ),
                DataValue::Control(morph),
            ]),
            BLOCK_128,
            &mut pool,
            &ctx_mono,
        );
        wt_pcm.extend_from_slice(o[0].as_audio().expect("wt").as_raw());
        o.return_to_pool(&mut pool);
    }
    let wt_gain_jump = (wt_pcm[2 * BLOCK_128] - wt_pcm[2 * BLOCK_128 - 1]).abs();
    let wt_morph_jump = (wt_pcm[5 * BLOCK_128] - wt_pcm[5 * BLOCK_128 - 1]).abs();
    assert!(
        wt_morph_jump < 0.08 && wt_gain_jump < 0.06,
        "Wavetable morph/gain step clicked: morph={wt_morph_jump:.4}, gain={wt_gain_jump:.4}"
    );

    let mut fm = FmSynthNode::new(4);
    fm.activate(f64::from(SR_48K), BLOCK_128);
    fm.op1_attack = 0.001;
    fm.op1_sustain = 1.0;
    fm.op2_attack = 0.001;
    fm.op2_sustain = 1.0;
    fm.op2_level = 0.85;
    fm.op4_attack = 0.001;
    fm.op4_sustain = 1.0;
    fm.op4_level = 0.75;
    fm.fm_depth = 0.0;
    fm.feedback = 0.0;
    fm.handle_midi_event(note_on(0, 0, NOTE_C4, 0.90));
    let mut fm_l = Vec::new();
    for blk in 0..8_usize {
        if blk == 4 {
            fm.fm_depth = 6.0;
            fm.feedback = 1.2;
        }
        let b = fm.create_input_batch(&mut pool);
        let o = fm.process_buffer(b, BLOCK_128, &mut pool, &ctx_st);
        for &[l, _] in o[0]
            .as_audio()
            .expect("fm")
            .as_raw()
            .as_chunks::<STEREO_CH>()
            .0
        {
            fm_l.push(l);
        }
        o.return_to_pool(&mut pool);
    }
    let fm_jump = (fm_l[4 * BLOCK_128] - fm_l[4 * BLOCK_128 - 1]).abs();
    assert!(
        fm_jump < 0.18,
        "FM fm_depth/feedback step clicked at block boundary: {fm_jump:.4}"
    );

    let mut md = ModalSynthNode::default();
    md.activate(f64::from(SR_48K), BLOCK_128);
    md.handle_midi_event(note_on(0, 0, NOTE_C4, 0.90));
    let mut md_pcm = Vec::new();
    for blk in 0..8_usize {
        let (damp, bright) = if blk < 4 { (0.90, 0.95) } else { (0.05, 0.05) };
        let o = md.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(pool.get_audio_buffer_zeroed(BLOCK_128, MONO_CH)),
                DataValue::None,
                DataValue::Control(F0_C4_HZ),
                DataValue::Control(damp),
                DataValue::Control(bright),
                DataValue::Control(Material::TonaBar as u8 as f32),
                DataValue::Control(1.0),
            ]),
            BLOCK_128,
            &mut pool,
            &ctx_mono,
        );
        md_pcm.extend_from_slice(o[0].as_audio().expect("md").as_raw());
        o.return_to_pool(&mut pool);
    }
    set_allow_pool_expansion(false);
    let md_jump = (md_pcm[4 * BLOCK_128] - md_pcm[4 * BLOCK_128 - 1]).abs();
    assert!(
        md_jump < 0.12,
        "ModalSynth damp/bright step clicked: {md_jump:.4}"
    );
}

#[test]
fn ml103_granular_gain_smoother_gaussian_zero_endpoints_and_modulated_size() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx_st = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);

    let mut gr = GranularNode::default();
    gr.max_grains = 1;
    gr.handle_message(GraphMessage::LoadSample {
        note: NOTE_C4,
        data: Arc::new(vec![1.0_f32; 96_000]),
        sample_rate: Some(SR_48K),
        channels: Some(MONO_CH),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    gr.activate(f64::from(SR_48K), BLOCK_128);

    let mut gr_l = Vec::new();
    for blk in 0..900_usize {
        if blk == 300 {
            gr.set_parameter("gain", DataValue::Control(0.0));
        }
        let size_val = if blk == 0 {
            let mut mod_size = pool.get_audio_buffer_zeroed(BLOCK_128, MONO_CH);
            mod_size.as_raw_mut().fill(2_500.0);
            DataValue::Audio(mod_size)
        } else {
            DataValue::Control(2_500.0)
        };
        let mut slots: Vec<DataValue> = (0..15).map(|_| DataValue::None).collect();
        slots[0] = DataValue::Control(0.0);
        slots[1] = DataValue::Control(0.0);
        slots[2] = size_val;
        slots[3] = DataValue::Control(0.1);
        slots[6] = DataValue::Control(0.0);
        slots[7] = DataValue::Control(if blk == 0 { 1.0 } else { 0.0 });
        slots[13] = DataValue::Control(GrainEnvelope::Gaussian as u8 as f32);
        let o = gr.process_buffer(DataBatch::new(slots), BLOCK_128, &mut pool, &ctx_st);
        for &[l, _] in o[0]
            .as_audio()
            .expect("gr")
            .as_raw()
            .as_chunks::<STEREO_CH>()
            .0
        {
            gr_l.push(l);
        }
        o.return_to_pool(&mut pool);
    }
    set_allow_pool_expansion(false);

    assert_eq!(
        gr_l[0], 0.0,
        "Gaussian grain window must start at exact 0.0 without G0 pedestal, got {}",
        gr_l[0]
    );
    assert!(
        gr.active_voices() >= 1,
        "2500ms audio-modulated grain must still be active at 2.4s (was wrongly clamped to 1000ms)"
    );
    let gain_boundary = 300 * BLOCK_128;
    let gr_gain_jump = (gr_l[gain_boundary] - gr_l[gain_boundary - 1]).abs();
    assert!(
        gr_gain_jump < 0.05,
        "Granular gain 1.0 -> 0.0 step clicked at block boundary: {gr_gain_jump:.4}"
    );
}

#[test]
fn ml103_phaser_stage_crossfade_quad_channels_and_polysynth_sr_dc_blocker() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx_st = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);

    let mut phaser = PhaserNode::default();
    let mut ph_l = Vec::new();
    let mut ph_phase = 0.0_f32;
    for blk in 0..9_usize {
        let stages = if (3..=5).contains(&blk) { 12.0 } else { 2.0 };
        let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_128, STEREO_CH);
        for pair in in_buf.as_raw_mut().as_chunks_mut::<STEREO_CH>().0 {
            let s = 0.5 * ph_phase.sin();
            ph_phase = (ph_phase + core::f32::consts::TAU * F0_A3_HZ / SR_48K)
                .rem_euclid(core::f32::consts::TAU);
            *pair = [s, s];
        }
        let o = phaser.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(1.2),
                DataValue::Control(0.85),
                DataValue::Control(0.75),
                DataValue::Control(stages),
                DataValue::Control(1.0),
            ]),
            BLOCK_128,
            &mut pool,
            &ctx_st,
        );
        for &[l, _] in o[0]
            .as_audio()
            .expect("ph")
            .as_raw()
            .as_chunks::<STEREO_CH>()
            .0
        {
            ph_l.push(l);
        }
        o.return_to_pool(&mut pool);
    }
    let ph_max_step = max_abs_step(&ph_l[BLOCK_128..]);
    assert!(
        ph_max_step < 0.09,
        "Phaser stages 2->12->2 transition clicked: max_step={ph_max_step:.4}"
    );

    let ctx_quad = ProcessContext::new(SR_48K, QUAD_CH, u64::MAX);
    let mut ph_quad = PhaserNode::default();
    let mut quad_in = AudioBuffer::from_pooled(
        PooledBuffer::new(vec![f32::NAN; BLOCK_128 * QUAD_CH]),
        QUAD_CH,
    );
    for f in 0..BLOCK_128 {
        quad_in.as_raw_mut()[f * QUAD_CH] = 0.4;
        quad_in.as_raw_mut()[f * QUAD_CH + 1] = 0.4;
    }
    let qo = ph_quad.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(quad_in),
            DataValue::Control(1.0),
            DataValue::Control(0.8),
            DataValue::Control(0.6),
            DataValue::Control(6.0),
            DataValue::Control(1.0),
        ]),
        BLOCK_128,
        &mut pool,
        &ctx_quad,
    );
    assert!(
        qo[0]
            .as_audio()
            .expect("quad")
            .as_raw()
            .iter()
            .all(|s| s.is_finite()),
        "PhaserNode must sanitize and process channels >= 2 in 4-channel buffers"
    );
    qo.return_to_pool(&mut pool);

    let measure_dc_decay = |sr: f32, pool: &mut AudioBufferPool| -> f32 {
        let mut ps = PolySynthNode::new(4);
        ps.activate_impl(f64::from(sr), BLOCK_256);
        ps.dc_x = [1.0, 1.0];
        ps.dc_y = [1.0, 1.0];
        let c = ProcessContext {
            channels: STEREO_CH,
            sample_rate: f64::from(sr),
            param_slices: &[None; MAX_NODE_PARAMS],
            ..ProcessContext::default()
        };
        let mut rem = (0.040 * sr).round() as usize;
        let mut last = 1.0_f32;
        while rem > 0 {
            let n = rem.min(BLOCK_256);
            let b = ps.create_input_batch(pool);
            let o = ps.process_buffer(b, n, pool, &c);
            last = o[0].as_audio().expect("ps").as_raw()[(n - 1) * STEREO_CH];
            o.return_to_pool(pool);
            rem -= n;
        }
        last
    };
    let dc_44k = measure_dc_decay(SR_44K1, &mut pool);
    let dc_192k = measure_dc_decay(SR_192K, &mut pool);
    set_allow_pool_expansion(false);
    assert!(
        (dc_44k - dc_192k).abs() < 0.03,
        "PolySynth output DC blocker is not SR-invariant at t=40ms: 44.1k={dc_44k:.4} vs 192k={dc_192k:.4}"
    );
}

#[must_use]
fn build_test_sequencer() -> SequencerNode {
    let mut seq = SequencerNode::default();
    for pat in &mut seq.sequence_data.tracks[0].patterns {
        pat.length = 4;
    }
    for (slot, midi_note) in [(0_usize, 48_u8), (3, 55), (12, 72), (15, 79)] {
        seq.sequence_data.tracks[0].patterns[slot].add_note(NoteEvent {
            step: 0.0,
            note: midi_note,
            note_index: usize::from(midi_note),
            duration: 1.0,
            velocity: 0.90,
            ..NoteEvent::default()
        });
    }
    seq
}

#[test]
fn ml103_sequencer_pattern_slots_up_to_15_zero_rt_alloc() {
    const LOOP_SAMPLES_48K: i64 = 24_000;
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    assert_eq!(PATTERNS_PER_TRACK, 16);
    assert!(core::mem::size_of::<SequencerNode>() <= MAX_INLINE_NODE_BYTES);
    let (mut seq_param, mut seq_ctrl) = (build_test_sequencer(), build_test_sequencer());
    let mut fm = FmSynthNode::new(4);
    fm.activate(f64::from(SR_48K), BLOCK_256);
    let mut pool = AudioBufferPool::new();
    prewarm_pool(&mut pool, BLOCK_256, STEREO_CH);
    pool.set_expansion_policy(false);
    let mut tr = Transport {
        playing: true,
        bpm: 120.0,
        ..Transport::default()
    };
    let ctx_base = ProcessContext::default();

    let ((p12, p15, c12, c15, c_nan, c_neg, audio_rms), rt_delta) = measure_thread_rt_heap(|| {
        let mut run_step = |seq: &mut SequencerNode, pos: i64, ctrl_pat: Option<f32>| -> u8 {
            tr.position_samples = pos;
            let ctx = ProcessContext {
                sample_rate: f64::from(SR_48K),
                channels: STEREO_CH,
                transport: &tr,
                realtime_safety_checks: true,
                budget_micros: 5_000,
                param_slices: &[None; MAX_NODE_PARAMS],
                ..ctx_base
            };
            let pat_v = ctrl_pat.map_or(DataValue::None, DataValue::Control);
            let in_b = fill_pooled_batch(&mut pool, [DataValue::None, DataValue::None, pat_v]);
            let out_b = seq.process_buffer(in_b, BLOCK_256, &mut pool, &ctx);
            let mut hit = 0_u8;
            if let DataValue::Midi(midi_buf) = &out_b[0] {
                for &ev in midi_buf.as_ref() {
                    if let MidiEvent::NoteOn { note, .. } = ev.event {
                        hit = note;
                    }
                    fm.handle_midi_event(ev);
                }
            }
            out_b.return_to_pool(&mut pool);
            hit
        };

        seq_param.set_parameter("pattern", DataValue::Control(12.0));
        let n_p12 = run_step(&mut seq_param, 0, None);
        seq_param.set_parameter("pattern", DataValue::Control(15.0));
        let n_p15 = run_step(&mut seq_param, LOOP_SAMPLES_48K, None);
        let n_c12 = run_step(&mut seq_ctrl, 0, Some(12.0));
        let n_c15 = run_step(&mut seq_ctrl, LOOP_SAMPLES_48K, Some(15.0));
        let n_nan = run_step(&mut seq_ctrl, 2 * LOOP_SAMPLES_48K, Some(f32::NAN));
        let n_neg = run_step(&mut seq_ctrl, 3 * LOOP_SAMPLES_48K, Some(-2.0));

        let ctx_fm = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);
        let fm_in = fm.create_input_batch(&mut pool);
        let fm_out = fm.process_buffer(fm_in, BLOCK_256, &mut pool, &ctx_fm);
        let raw = fm_out[0].as_audio().expect("fm audio").as_raw();
        assert!(raw.iter().all(|s| s.is_finite()));
        let rms = rms_f64(raw);
        fm_out.return_to_pool(&mut pool);
        (n_p12, n_p15, n_c12, n_c15, n_nan, n_neg, rms)
    });
    set_allow_pool_expansion(false);

    assert_eq!((p12, p15), (72, 79));
    assert_eq!((c12, c15, c_nan, c_neg), (72, 79, 79, 79));
    assert_eq!(seq_ctrl.current_pattern_index, 15);
    assert_eq!(rt_delta, RtHeapDelta::default());
    assert!(audio_rms > 0.005, "rms={audio_rms}");
}
