//! Synth Behavioral, Parity, Sample-Rate Invariance, and Throughput Proof Suite:
//! 1. `P1-2`: `SynthNode` 8-voice (`3osc + sub + 2xSVF`) `512`-frame stereo throughput @ `48 kHz`
//!    `< 350 µs` median over 200 warm blocks + scalar/SIMD parity + all 4 `SynthNode` sample-rate
//!    invariants across `44.1 / 48 / 96 kHz` (`VIBRATO_FADE_IN` duration, `SYNTH_NOISE_LP` Hz cutoff,
//!    `DC_BLOCK` `3.8 Hz` pole, and voice `osc.sample_rate` propagation).
//! 2. `P1-3`: `FmSynthNode` 8-voice `512`-frame stereo throughput @ `48 kHz` `< 400 µs` median over
//!    200 warm blocks + `cross_mod_depth == 0` vs `> 0` accuracy & transition hygiene + `0`-level
//!    operator skip parity + 8-voice `f32x8` vs 1-voice scalar parity across `Cascade`, `DualPair`,
//!    `Feedback`, and `Bell` (including partial `< 8` voice tails).
//! 3. `P1-4`: `PolySynthNode` 8-voice `#saw` + `#diode` `< 280 µs`, `#saw` + `#korg35` `< 280 µs`,
//!    and `#piano` `< 280 µs` median over 200 warm blocks @ `48 kHz` + `< 1e-3` / `< 0.15 dB`
//!    waveform/spectral parity.
//! 4. `P2-2`: `MultiTapDelayNode`, `PhaseDistortionNode`, `SubharmonicNode`, `VectorSynthNode`
//!    precision, equal-power law, continuity, finite/DC hygiene + zero real-time heap allocations
//!    across all optimized hot paths.

#![cfg(all(feature = "all_modules", feature = "simd", feature = "std"))]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use tonband::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    dsp::{filter_diode::DiodeLadderCoeffs, filter_korg35::Korg35Coeffs},
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataType, DataValue, GraphNode, ProcessContext},
    modules::{
        FmSynthNode, MultiTapDelayNode, PhaseDistortionNode, PolySynthNode, SubharmonicNode,
        SynthNode, VectorSynthNode,
        fm::FmAlgorithm,
        phase_distortion::{
            CZ_WAVE_DOUBLE_SINE, CZ_WAVE_PULSE, CZ_WAVE_RESO_SAW, CZ_WAVE_RESO_TRAPEZOID,
            CZ_WAVE_RESO_TRIANGLE, CZ_WAVE_SAW, CZ_WAVE_SAW_PULSE, CZ_WAVE_SQUARE,
            PhaseDistortionKernel,
        },
        poly_synth::{OscillatorVoice, PolySynthFilterType, PolySynthPatch, Voice},
        subharmonic::{SUB_WAVE_SINE, evaluate_sub_waveform_blep},
        vector_synth::compute_vector_gains,
    },
};

struct RtTrackingAllocator;

static RT_ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
static RT_DEALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
static BENCH_SERIAL_LOCK: Mutex<()> = Mutex::new(());
static BENCH_LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    static TRACK_THIS_THREAD: Cell<bool> = const { Cell::new(false) };
}

// SAFETY: Delegates all allocations and deallocations directly to `std::alloc::System`
// while atomically counting allocations on threads that opt into `TRACK_THIS_THREAD`.
unsafe impl GlobalAlloc for RtTrackingAllocator {
    // SAFETY: `layout` is forwarded unchanged to `System::alloc`.
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if matches!(TRACK_THIS_THREAD.try_with(Cell::get), Ok(true)) {
            RT_ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Delegating directly to `System`.
        unsafe { System.alloc(layout) }
    }

    // SAFETY: `ptr` and `layout` are forwarded unchanged to `System::dealloc`.
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if matches!(TRACK_THIS_THREAD.try_with(Cell::get), Ok(true)) {
            RT_DEALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Delegating directly to `System`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: RtTrackingAllocator = RtTrackingAllocator;

struct RtAllocScope;

impl RtAllocScope {
    fn enter() -> Self {
        set_allow_pool_expansion(false);
        RT_ALLOCATIONS.store(0, Ordering::SeqCst);
        RT_DEALLOCATIONS.store(0, Ordering::SeqCst);
        TRACK_THIS_THREAD.with(|c| c.set(true));
        Self
    }

    #[must_use]
    fn counts() -> (usize, usize) {
        (
            RT_ALLOCATIONS.load(Ordering::SeqCst),
            RT_DEALLOCATIONS.load(Ordering::SeqCst),
        )
    }
}

impl Drop for RtAllocScope {
    fn drop(&mut self) {
        TRACK_THIS_THREAD.with(|c| c.set(false));
        set_allow_pool_expansion(true);
    }
}

const SAMPLE_RATE_44K1: f32 = 44_100.0;
const SAMPLE_RATE_48K: f32 = 48_000.0;
const SAMPLE_RATE_96K: f32 = 96_000.0;
const SAMPLE_RATES: [f32; 3] = [SAMPLE_RATE_44K1, SAMPLE_RATE_48K, SAMPLE_RATE_96K];

const BENCH_FRAMES: usize = 512;
const BENCH_CHANNELS: usize = 2;
const WARMUP_BLOCKS: usize = 30;
const MEASURED_BLOCKS: usize = 200;

const SYNTH_BUDGET_US: f64 = 350.0;
const FM_BUDGET_US: f64 = 400.0;
const POLY_DIODE_BUDGET_US: f64 = 280.0;
const POLY_KORG35_BUDGET_US: f64 = 280.0;
const POLY_PIANO_BUDGET_US: f64 = 280.0;

const CHORD_8_NOTES: [u8; 8] = [48, 52, 55, 59, 60, 64, 67, 71];
const CHORD_VELOCITY: f32 = 0.88;
const DB_AMPLITUDE_SCALE: f64 = 20.0;
const DB_POWER_SCALE: f64 = 10.0;
const ENERGY_FLOOR: f64 = 1.0e-24;
const DC_POLE_HZ: f64 = 3.8;
const DRIFT_LFO_HZ: f32 = 0.473;

#[cfg(unix)]
#[inline]
#[must_use]
fn thread_cpu_nanos() -> u64 {
    const NS_PER_SEC: u64 = 1_000_000_000;
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts points to a valid stack-allocated libc::timespec initialized before clock_gettime writes to it.
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut ts) };
    assert_eq!(rc, 0, "clock_gettime(CLOCK_THREAD_CPUTIME_ID) failed");
    (ts.tv_sec.max(0) as u64)
        .saturating_mul(NS_PER_SEC)
        .saturating_add(ts.tv_nsec.max(0) as u64)
}

#[must_use]
fn chord_note_ons(notes: &[u8], velocity: f32) -> Vec<TimedMidiEvent> {
    notes
        .iter()
        .map(|&note| TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity,
            },
        })
        .collect()
}

#[must_use]
fn chord_note_offs(notes: &[u8]) -> Vec<TimedMidiEvent> {
    notes
        .iter()
        .map(|&note| TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel: 0,
                note,
                velocity: 0.0,
            },
        })
        .collect()
}

fn build_batch(
    node: &dyn GraphNode,
    audio_inputs: &[Option<&[f32]>],
    midi_events: &[TimedMidiEvent],
    overrides: &[(&str, f32)],
    frames: usize,
    channels: usize,
    pool: &mut AudioBufferPool,
) -> DataBatch {
    let def = node.definition();
    let mut batch = DataBatch::default();
    let mut audio_port_cursor = 0_usize;
    for port in &def.inputs {
        if let Some(&(_, v)) = overrides.iter().find(|&&(name, _)| name == port.name) {
            batch.push(DataValue::Control(v));
            continue;
        }
        let is_pure_audio = port.data_types.contains(&DataType::Audio)
            && !port.data_types.contains(&DataType::Control);
        if is_pure_audio {
            let maybe_src = audio_inputs.get(audio_port_cursor).copied().flatten();
            audio_port_cursor += 1;
            if let Some(src) = maybe_src {
                let mut buf = pool.get_audio_buffer(frames, channels);
                let raw = buf.as_raw_mut();
                let copy_len = (frames * channels).min(src.len());
                raw[..copy_len].copy_from_slice(&src[..copy_len]);
                if copy_len < frames * channels {
                    raw[copy_len..frames * channels].fill(0.0);
                }
                batch.push(DataValue::Audio(buf));
            } else {
                batch.push(DataValue::None);
            }
        } else if port.data_types.contains(&DataType::Midi) {
            if midi_events.is_empty() {
                batch.push(DataValue::None);
            } else {
                let mut mb = pool.get_midi_buffer();
                mb.as_vec_mut().extend_from_slice(midi_events);
                batch.push(DataValue::Midi(mb));
            }
        } else {
            batch.push(DataValue::None);
        }
    }
    batch
}

#[must_use]
fn measure_node_median_us(
    node: &mut dyn GraphNode,
    initial_midi: &[TimedMidiEvent],
    overrides: &[(&str, f32)],
) -> (f64, f64, f64, f64) {
    let _guard = BENCH_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut transport = tonband::graph::Transport {
        playing: true,
        ..Default::default()
    };

    for blk in 0..WARMUP_BLOCKS {
        let midi = if blk == 0 { initial_midi } else { &[] };
        transport.position_samples = (blk * BENCH_FRAMES) as i64;
        let mut ctx = ProcessContext::new(SAMPLE_RATE_48K, BENCH_CHANNELS, 0);
        ctx.transport = &transport;
        let batch = build_batch(node, &[], midi, overrides, BENCH_FRAMES, 2, &mut pool);
        let mut out = node.process_buffer(batch, BENCH_FRAMES, &mut pool, &ctx);
        let rendered = out.take_audio(0, &mut pool).expect("audio output");
        pool.return_audio_buffer(rendered);
    }

    let mut samples_us = Vec::with_capacity(MEASURED_BLOCKS);
    let mut energy_acc = 0.0_f64;
    for blk in 0..MEASURED_BLOCKS {
        transport.position_samples = ((WARMUP_BLOCKS + blk) * BENCH_FRAMES) as i64;
        let mut ctx = ProcessContext::new(SAMPLE_RATE_48K, BENCH_CHANNELS, 0);
        ctx.transport = &transport;
        let batch = build_batch(node, &[], &[], overrides, BENCH_FRAMES, 2, &mut pool);
        #[cfg(unix)]
        let (mut out, elapsed_us) = {
            const NS_PER_US: f64 = 1_000.0;
            let t0 = thread_cpu_nanos();
            let out = node.process_buffer(batch, BENCH_FRAMES, &mut pool, &ctx);
            let dt_us = (thread_cpu_nanos().saturating_sub(t0) as f64) / NS_PER_US;
            (out, dt_us)
        };
        #[cfg(not(unix))]
        let (mut out, elapsed_us) = {
            const US_PER_SEC: f64 = 1.0e6;
            let t0 = std::time::Instant::now();
            let out = node.process_buffer(batch, BENCH_FRAMES, &mut pool, &ctx);
            (out, t0.elapsed().as_secs_f64() * US_PER_SEC)
        };
        let rendered = out.take_audio(0, &mut pool).expect("audio output");
        let raw = rendered.as_raw();
        for &s in raw.iter().take(BENCH_FRAMES * BENCH_CHANNELS) {
            assert!(s.is_finite(), "non-finite sample in benchmark output");
            energy_acc += f64::from(s) * f64::from(s);
        }
        pool.return_audio_buffer(rendered);
        samples_us.push(elapsed_us);
    }

    samples_us.sort_by(f64::total_cmp);
    let median = samples_us[samples_us.len() / 2];
    let p10 = samples_us[samples_us.len() / 10];
    let p90 = samples_us[(samples_us.len() * 9) / 10];
    let rms = (energy_acc / (MEASURED_BLOCKS * BENCH_FRAMES * BENCH_CHANNELS) as f64).sqrt();
    (median, p10, p90, rms)
}

#[must_use]
fn render_stereo_frames(
    node: &mut dyn GraphNode,
    sr: f32,
    total_frames: usize,
    block_frames: usize,
    first_midi: &[TimedMidiEvent],
    overrides: &[(&str, f32)],
) -> Vec<f32> {
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut transport = tonband::graph::Transport::default();
    let mut out_stereo = Vec::with_capacity(total_frames * BENCH_CHANNELS);
    let mut rendered_frames = 0_usize;
    let mut first = true;
    while rendered_frames < total_frames {
        let cur_frames = (total_frames - rendered_frames).min(block_frames);
        transport.position_samples = rendered_frames as i64;
        let mut ctx = ProcessContext::new(sr, BENCH_CHANNELS, 0);
        ctx.transport = &transport;
        let midi = if first { first_midi } else { &[] };
        first = false;
        let batch = build_batch(
            node,
            &[],
            midi,
            overrides,
            cur_frames,
            BENCH_CHANNELS,
            &mut pool,
        );
        let mut out = node.process_buffer(batch, cur_frames, &mut pool, &ctx);
        let buf = out.take_audio(0, &mut pool).expect("audio output");
        out_stereo.extend_from_slice(&buf.as_raw()[..cur_frames * BENCH_CHANNELS]);
        pool.return_audio_buffer(buf);
        rendered_frames += cur_frames;
    }
    out_stereo
}

#[must_use]
fn extract_left(stereo: &[f32]) -> Vec<f32> {
    stereo.as_chunks::<2>().0.iter().map(|ch| ch[0]).collect()
}

#[must_use]
fn rms_db(samples: &[f32]) -> f64 {
    let mean_sq = samples
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum::<f64>()
        / (samples.len().max(1) as f64);
    DB_POWER_SCALE * mean_sq.max(ENERGY_FLOOR).log10()
}

#[must_use]
fn goertzel_amp_db(signal: &[f32], freq_hz: f64, sample_rate: f64) -> f64 {
    let n = signal.len().max(2) as f64;
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (i, &s) in signal.iter().enumerate() {
        let hann = 0.5 * (1.0 - (core::f64::consts::TAU * (i as f64) / (n - 1.0)).cos());
        let ang = core::f64::consts::TAU * freq_hz * (i as f64) / sample_rate;
        re += f64::from(s) * hann * ang.cos();
        im -= f64::from(s) * hann * ang.sin();
    }
    let amp = (re.hypot(im) / (n * 0.25)).max(1.0e-12);
    DB_AMPLITUDE_SCALE * amp.log10()
}

#[must_use]
fn band_power_avg(signal: &[f32], f_lo: f64, f_hi: f64, bins: usize, sr: f64) -> f64 {
    const WIN: usize = 512;
    if signal.len() < WIN {
        return ENERGY_FLOOR;
    }
    let hann: [f64; WIN] = core::array::from_fn(|n| {
        0.5 * (1.0 - (core::f64::consts::TAU * (n as f64) / ((WIN - 1) as f64)).cos())
    });
    let probes: Vec<(f64, f64)> = (0..bins)
        .map(|b| {
            let hz = f_lo + (f_hi - f_lo) * ((b as f64 + 0.5) / (bins as f64));
            let w = core::f64::consts::TAU * hz / sr;
            (2.0 * w.cos(), w.sin())
        })
        .collect();
    let (mut total, mut segs, mut off) = (0.0_f64, 0_usize, 0_usize);
    while off + WIN <= signal.len() {
        for &(c2, sw) in &probes {
            let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
            for (&x, &w) in signal[off..off + WIN].iter().zip(&hann) {
                (s1, s2) = (f64::from(x) * w + c2 * s1 - s2, s1);
            }
            let (re, im) = (s1 - 0.5 * c2 * s2, sw * s2);
            total += re * re + im * im;
        }
        segs += 1;
        off += WIN / 2;
    }
    (total / ((segs * bins) as f64 * (WIN as f64) * 0.375)).max(ENERGY_FLOOR)
}

#[must_use]
fn spread(vals: &[f64]) -> f64 {
    let lo = vals.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    hi - lo
}

#[test]
fn test_ml70b_p1_2_synth_node_throughput_parity_and_sample_rate_invariants() {
    let _serial = BENCH_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    // 1. 8-voice (3osc + sub + 2xSVF) active filter-decay throughput < 350 µs median
    let mut bench_synth = SynthNode::new(12);
    bench_synth.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    let synth_overrides = [
        ("cutoff", 1_800.0_f32),
        ("resonance", 0.35),
        ("detune", 0.006),
        ("env_mod", 4_000.0),
        ("attack", 0.005),
        ("decay", 4.0),
        ("sustain", 0.65),
        ("release", 0.4),
        ("drive", 0.25),
        ("osc1_waveform", 0.0),
        ("osc2_waveform", 0.0),
        ("osc3_waveform", 1.0),
    ];
    let midi_8 = chord_note_ons(&CHORD_8_NOTES, CHORD_VELOCITY);
    let (med_sweep_us, p10_us, p90_us, synth_rms) =
        measure_node_median_us(&mut bench_synth, &midi_8, &synth_overrides);
    eprintln!(
        "[ML.70b P1-2 Synth 8v sweep] median={med_sweep_us:.2} µs (p10={p10_us:.2}, p90={p90_us:.2}), rms={synth_rms:.4}"
    );
    assert!(
        synth_rms > 0.02,
        "P1-2 Synth 8v benchmark must render audible audio, got rms={synth_rms}"
    );

    // 2. Scalar (`block=7`) vs SIMD (`block=512`) parity over 3,584 frames (`7 * 512`)
    let total_parity_frames = 3_584_usize;
    let single_note = chord_note_ons(&[60], 0.85);
    let mut synth_simd = SynthNode::new(8);
    let mut synth_scalar = SynthNode::new(8);
    synth_simd.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    synth_scalar.activate(f64::from(SAMPLE_RATE_48K), 7);
    for v in &mut synth_simd.voice_mgr.voices {
        v.set_warmth(0.0);
    }
    for v in &mut synth_scalar.voice_mgr.voices {
        v.set_warmth(0.0);
    }
    let parity_overrides = [
        ("cutoff", 2_400.0_f32),
        ("resonance", 0.40),
        ("detune", 0.005),
        ("env_mod", 3_000.0),
        ("attack", 0.005),
        ("decay", 0.35),
        ("sustain", 0.70),
        ("drive", 0.30),
        ("lfo_rate", 4.5),
        ("lfo_depth", 0.25),
        ("lfo_dest", 3.0),
        ("osc1_waveform", 0.0),
        ("osc2_waveform", 2.0),
        ("osc3_waveform", 1.0),
    ];
    let render_left48 = |node: &mut SynthNode,
                         blk: usize,
                         midi: &[TimedMidiEvent],
                         ov: &[(&str, f32)]|
     -> Vec<f32> {
        extract_left(&render_stereo_frames(
            node,
            SAMPLE_RATE_48K,
            total_parity_frames,
            blk,
            midi,
            ov,
        ))
    };
    let out_simd = render_left48(
        &mut synth_simd,
        BENCH_FRAMES,
        &single_note,
        &parity_overrides,
    );
    let out_scalar = render_left48(&mut synth_scalar, 7, &single_note, &parity_overrides);
    let rms_diff_db = (rms_db(&out_simd[512..]) - rms_db(&out_scalar[512..])).abs();
    assert!(
        rms_diff_db < 0.15,
        "P1-2 Synth scalar vs SIMD RMS diff {rms_diff_db:.4} dB >= 0.15 dB"
    );
    let (f0_c4, sr48_f64) = (261.625_55_f64, f64::from(SAMPLE_RATE_48K));
    for h in 1..=5 {
        let h_simd = goertzel_amp_db(&out_simd[1_024..], f0_c4 * f64::from(h), sr48_f64);
        let h_scal = goertzel_amp_db(&out_scalar[1_024..], f0_c4 * f64::from(h), sr48_f64);
        assert!(
            (h_simd - h_scal).abs() < 0.25,
            "P1-2 Synth harmonic H{h} scalar vs SIMD diff {:.4} dB >= 0.25 dB",
            (h_simd - h_scal).abs()
        );
    }

    // Also test 8-voice lockstep SVF (`blk=512`) vs scalar (`blk=7`) + 0-gain osc skip parity
    let (mut lock_simd, mut lock_scal) = (SynthNode::new(12), SynthNode::new(12));
    lock_simd.activate(sr48_f64, BENCH_FRAMES);
    lock_scal.activate(sr48_f64, 7);
    for n in [&mut lock_simd, &mut lock_scal] {
        for v in &mut n.voice_mgr.voices {
            v.set_warmth(0.0);
        }
    }
    let lock_a = render_left48(&mut lock_simd, BENCH_FRAMES, &midi_8, &synth_overrides);
    let lock_b = render_left48(&mut lock_scal, 7, &midi_8, &synth_overrides);
    let lock_rms_diff = (rms_db(&lock_a[512..]) - rms_db(&lock_b[512..])).abs();
    assert!(
        lock_rms_diff < 0.15,
        "P1-2 Synth 8v lockstep vs scalar RMS diff {lock_rms_diff:.4} dB >= 0.15 dB"
    );

    let (mut skip_simd, mut skip_scalar) = (SynthNode::new(4), SynthNode::new(4));
    skip_simd.activate(sr48_f64, BENCH_FRAMES);
    skip_scalar.activate(sr48_f64, 7);
    for node in [&mut skip_simd, &mut skip_scalar] {
        node.set_parameter("osc_mix", DataValue::Control(0.0));
        node.set_parameter("sub_level", DataValue::Control(0.0));
    }
    let skip_overrides = [("cutoff", 18_000.0_f32), ("env_mod", 0.0), ("sustain", 1.0)];
    let skip_a = render_left48(&mut skip_simd, BENCH_FRAMES, &single_note, &skip_overrides);
    let skip_b = render_left48(&mut skip_scalar, 7, &single_note, &skip_overrides);
    let skip_max_diff = max_abs_diff(&skip_a, &skip_b);
    assert!(
        skip_max_diff < 2.0e-3,
        "P1-2 Synth 0-gain oscillator skip scalar vs SIMD max_diff={skip_max_diff:e} >= 2e-3"
    );

    // 3. All 4 SynthNode sample-rate invariants across 44.1 / 48 / 96 kHz:
    // (a) VIBRATO_FADE_IN duration in seconds
    let mut vib_sideband_rel_dbs = Vec::new();
    for sr in SAMPLE_RATES {
        let mut s_vib = SynthNode::new(4);
        s_vib.activate(f64::from(sr), BENCH_FRAMES);
        s_vib.set_parameter("osc_mix", DataValue::Control(0.0));
        s_vib.set_parameter("sub_level", DataValue::Control(0.0));
        for v in &mut s_vib.voice_mgr.voices {
            v.set_warmth(0.0);
        }
        let frames_50ms = (0.050 * sr).round() as usize;
        let vib_ov = [
            ("osc1_waveform", 3.0_f32),
            ("cutoff", 20_000.0),
            ("env_mod", 0.0),
            ("attack", 0.001),
            ("sustain", 1.0),
            ("lfo_rate", 45.0),
            ("lfo_depth", 1.0),
            ("lfo_dest", 0.0),
        ];
        let pcm = extract_left(&render_stereo_frames(
            &mut s_vib,
            sr,
            frames_50ms,
            64,
            &chord_note_ons(&[69], 1.0),
            &vib_ov,
        ));
        let w_start = (0.010 * sr).round() as usize;
        let w_end = (0.045 * sr).round() as usize;
        let carrier_db = goertzel_amp_db(&pcm[w_start..w_end], 440.0, f64::from(sr));
        let sb_upper_db = goertzel_amp_db(&pcm[w_start..w_end], 485.0, f64::from(sr));
        vib_sideband_rel_dbs.push(sb_upper_db - carrier_db);
    }
    let vib_sr_spread = spread(&vib_sideband_rel_dbs);

    // (b) SYNTH_NOISE_LP cutoff in Hz
    let mut noise_tilts_db = Vec::new();
    for sr in SAMPLE_RATES {
        let mut s_noise = SynthNode::new(4);
        s_noise.activate(f64::from(sr), BENCH_FRAMES);
        s_noise.set_parameter("sub_level", DataValue::Control(0.0));
        let frames_half_sec = (0.40 * sr).round() as usize;
        let noise_ov = [
            ("noise", 1.0_f32),
            ("cutoff", 20_000.0),
            ("env_mod", 0.0),
            ("attack", 0.001),
            ("sustain", 1.0),
        ];
        let pcm = extract_left(&render_stereo_frames(
            &mut s_noise,
            sr,
            frames_half_sec,
            BENCH_FRAMES,
            &chord_note_ons(&[60], 1.0),
            &noise_ov,
        ));
        let steady = &pcm[(0.05 * sr) as usize..];
        let lo_p = band_power_avg(steady, 400.0, 1_200.0, 16, f64::from(sr));
        let hi_p = band_power_avg(steady, 6_000.0, 9_000.0, 16, f64::from(sr));
        noise_tilts_db.push(DB_POWER_SCALE * (hi_p / lo_p).log10());
    }
    let noise_tilt_spread = spread(&noise_tilts_db);

    // (c) DC_BLOCK 3.8 Hz pole time-constant invariance
    let expected_dc_50ms = (0.5_f64 * (-core::f64::consts::TAU * DC_POLE_HZ * 0.050).exp()) as f32;
    let mut dc_max_err = 0.0_f32;
    for sr in SAMPLE_RATES {
        let mut s_dc = SynthNode::new(4);
        s_dc.activate(f64::from(sr), BENCH_FRAMES);
        s_dc.set_parameter("gain", DataValue::Control(0.0));
        s_dc.dc_x = [0.0, 0.0];
        s_dc.dc_y = [0.5, 0.5];
        let frames_50ms = (0.050 * sr).round() as usize;
        let _dc_pcm = render_stereo_frames(
            &mut s_dc,
            sr,
            frames_50ms,
            64,
            &chord_note_ons(&[60], 1.0),
            &[("attack", 0.001), ("sustain", 1.0)],
        );
        dc_max_err = dc_max_err.max((s_dc.dc_y[0] - expected_dc_50ms).abs());
    }

    // (d) Voice oscillator `sample_rate` propagation across activate + trigger
    let mut osc_sr_mismatch = false;
    let mut max_drift_phase_err = 0.0_f32;
    for sr in SAMPLE_RATES {
        let mut s_sr = SynthNode::new(4);
        s_sr.activate(f64::from(sr), BENCH_FRAMES);
        let frames_half_sec = (0.50 * sr).round() as usize;
        let _sr_pcm = render_stereo_frames(
            &mut s_sr,
            sr,
            frames_half_sec,
            BENCH_FRAMES,
            &chord_note_ons(&[69], 1.0),
            &[("attack", 0.001), ("sustain", 1.0)],
        );
        let active_v = s_sr
            .voice_mgr
            .voices
            .iter()
            .find(|v| v.active)
            .expect("active voice");
        if (active_v.osc1.sample_rate - sr).abs() > 0.5
            || (active_v.osc2.sample_rate - sr).abs() > 0.5
            || (active_v.osc3.sample_rate - sr).abs() > 0.5
            || (active_v.sub_osc.sample_rate - sr).abs() > 0.5
        {
            osc_sr_mismatch = true;
        }
        let expected_drift_phase = 0.50 * DRIFT_LFO_HZ;
        max_drift_phase_err =
            max_drift_phase_err.max((active_v.osc1.drift_phase - expected_drift_phase).abs());
    }

    eprintln!(
        "[ML.70b P1-2 SR check] vib_spread={vib_sr_spread:.2} dB, noise_tilt_spread={noise_tilt_spread:.2} dB, dc_err={dc_max_err:.5}, osc_sr_mismatch={osc_sr_mismatch}, drift_phase_err={max_drift_phase_err:.5}"
    );
    assert!(
        med_sweep_us < SYNTH_BUDGET_US,
        "P1-2 SynthNode 8v median {med_sweep_us:.2} µs >= {SYNTH_BUDGET_US:.1} µs budget"
    );
    assert!(
        vib_sr_spread < 1.2,
        "P1-2(a) vibrato fade-in SR spread {vib_sr_spread:.2} dB >= 1.2 dB ({vib_sideband_rel_dbs:?})"
    );
    assert!(
        noise_tilt_spread < 1.2,
        "P1-2(b) SYNTH_NOISE_LP spectral tilt SR spread {noise_tilt_spread:.2} dB >= 1.2 dB ({noise_tilts_db:?})"
    );
    assert!(
        dc_max_err < 0.008,
        "P1-2(c) DC blocker 50ms decay error {dc_max_err:.5} >= 0.008 (expected {expected_dc_50ms:.5})"
    );
    assert!(
        !osc_sr_mismatch && max_drift_phase_err < 0.005,
        "P1-2(d) voice oscillator sample_rate not propagated (mismatch={osc_sr_mismatch}, drift_phase_err={max_drift_phase_err:.5})"
    );
}

#[must_use]
fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0_f32, f32::max)
}

#[must_use]
fn render_48k(
    node: &mut dyn GraphNode,
    frames: usize,
    midi: &[TimedMidiEvent],
    ov: &[(&str, f32)],
) -> Vec<f32> {
    render_stereo_frames(node, SAMPLE_RATE_48K, frames, BENCH_FRAMES, midi, ov)
}

#[test]
fn test_ml70b_p1_3_fm_synth_node_throughput_cross_mod_and_simd_parity() {
    let _serial = BENCH_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    // 1. 8-voice 512-frame stereo throughput @ 48 kHz < 400 µs median (both 3-op default and 4-op + feedback)
    let midi_8 = chord_note_ons(&CHORD_8_NOTES, CHORD_VELOCITY);
    let mut fm_bench_default = FmSynthNode::new(16);
    fm_bench_default.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    let (med_fm_3op_us, p10_3op, p90_3op, fm_3op_rms) =
        measure_node_median_us(&mut fm_bench_default, &midi_8, &[]);

    let mut fm_bench_4op = FmSynthNode::new(16);
    fm_bench_4op.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    let fm_4op_overrides = [
        ("algo", FmAlgorithm::Cascade as u8 as f32),
        ("op4_level", 0.35_f32),
        ("feedback", 0.85),
        ("op2_decay", 4.0),
        ("op3_decay", 4.0),
        ("op4_decay", 4.0),
    ];
    let (med_fm_4op_us, p10_4op, p90_4op, fm_4op_rms) =
        measure_node_median_us(&mut fm_bench_4op, &midi_8, &fm_4op_overrides);
    eprintln!(
        "[ML.70b P1-3 FmSynth 8v] 3op_median={med_fm_3op_us:.2} µs (p10={p10_3op:.2}, p90={p90_3op:.2}, rms={fm_3op_rms:.4}) | 4op_fb_median={med_fm_4op_us:.2} µs (p10={p10_4op:.2}, p90={p90_4op:.2}, rms={fm_4op_rms:.4})"
    );
    assert!(fm_3op_rms > 0.02 && fm_4op_rms > 0.02);

    let check_fm_poly_vs_mono = |notes: &[u8], frames: usize, ov: &[(&str, f32)], label: &str| {
        let mut poly = FmSynthNode::new(16);
        poly.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
        let poly_pcm = render_48k(
            &mut poly,
            frames,
            &chord_note_ons(notes, CHORD_VELOCITY),
            ov,
        );
        let mut sum_1v = vec![0.0_f32; frames * BENCH_CHANNELS];
        for &note in notes {
            let mut mono = FmSynthNode::new(4);
            mono.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
            let n1 = chord_note_ons(&[note], CHORD_VELOCITY);
            for (dst, &src) in sum_1v
                .iter_mut()
                .zip(&render_48k(&mut mono, frames, &n1, ov))
            {
                *dst += src;
            }
        }
        let max_err = max_abs_diff(&poly_pcm, &sum_1v);
        assert!(
            max_err < 2.5e-3,
            "P1-3 FmSynth {}-voice vs mono-sum parity failed for {label}: max_err={max_err:e}",
            notes.len()
        );
    };
    for (label, algo, fb_val, op4_lvl) in [
        ("Cascade", FmAlgorithm::Cascade, 0.0_f32, 0.30_f32),
        ("DualPair", FmAlgorithm::DualPair, 0.0, 0.35),
        ("Feedback", FmAlgorithm::Cascade, 1.25, 0.40),
        ("Bell", FmAlgorithm::Bell, 0.45, 0.35),
    ] {
        let ov = [
            ("algo", algo as u8 as f32),
            ("feedback", fb_val),
            ("op4_level", op4_lvl),
            ("cutoff", 12_000.0_f32),
            ("resonance", 0.25),
            ("mod_env_amount", 0.35),
            ("lfo_rate", 5.0),
            ("lfo_depth", 0.20),
            ("lfo_dest", 0.0),
        ];
        check_fm_poly_vs_mono(&CHORD_8_NOTES, 2_048, &ov, label);
    }
    let bell_tail_ov = [
        ("algo", FmAlgorithm::Bell as u8 as f32),
        ("feedback", 0.7),
        ("op4_level", 0.30),
    ];
    check_fm_poly_vs_mono(&CHORD_8_NOTES[..5], 1_024, &bell_tail_ov, "Bell-5v-tail");

    // 3. `0`-level operator skip parity + envelope release completion
    let (mut fm_zero_op, mut fm_tiny_op) = (FmSynthNode::new(8), FmSynthNode::new(8));
    fm_zero_op.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    fm_tiny_op.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    let dyad = chord_note_ons(&[60, 64], 0.85);
    let zero_ov = [
        ("op3_level", 0.0),
        ("op4_level", 0.0),
        ("op1_release", 0.02),
    ];
    let tiny_ov = [
        ("op3_level", 1.0e-7),
        ("op4_level", 1.0e-7),
        ("op1_release", 0.02),
    ];
    let zero_pcm = render_48k(&mut fm_zero_op, 1_024, &dyad, &zero_ov);
    let tiny_pcm = render_48k(&mut fm_tiny_op, 1_024, &dyad, &tiny_ov);
    let zero_vs_tiny = max_abs_diff(&zero_pcm, &tiny_pcm);
    assert!(
        zero_vs_tiny < 1.0e-4,
        "P1-3 0-level operator skip diverged from 1e-7 level: {zero_vs_tiny:e}"
    );
    let rel_ov = [
        ("op1_release", 0.02),
        ("op2_release", 0.02),
        ("op3_release", 0.02),
        ("op4_release", 0.02),
    ];
    let _rel_pcm = render_48k(
        &mut fm_zero_op,
        24_000,
        &chord_note_offs(&[60, 64]),
        &rel_ov,
    );
    assert_eq!(
        fm_zero_op.active_voices(),
        0,
        "P1-3 voices with 0-level operators must still reach idle after release"
    );

    // 4. `cross_mod_depth == 0` vs `> 0` accuracy & transition cleanliness (`>0 -> 0 -> >0`)
    let two_notes = chord_note_ons(&[60, 67], 0.85);
    let mut fm_cm0 = FmSynthNode::new(8);
    let mut fm_cm_hi = FmSynthNode::new(8);
    fm_cm0.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    fm_cm_hi.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    let cm0_pcm = render_48k(&mut fm_cm0, 2_048, &two_notes, &[("cross_mod_depth", 0.0)]);
    let cm_hi_pcm = render_48k(
        &mut fm_cm_hi,
        2_048,
        &two_notes,
        &[("cross_mod_depth", 2.5)],
    );
    let skip_n = BENCH_FRAMES * BENCH_CHANNELS;
    let cm_effect_diff = max_abs_diff(&cm0_pcm[skip_n..], &cm_hi_pcm[skip_n..]);
    assert!(
        cm_effect_diff > 0.05,
        "P1-3 cross_mod_depth=2.5 must audibly modulate multi-voice FM, got diff={cm_effect_diff}"
    );
    let _cm_zero_trans = render_48k(&mut fm_cm_hi, 2_048, &[], &[("cross_mod_depth", 0.0)]);
    let cm_reenable = render_48k(&mut fm_cm_hi, 1_024, &[], &[("cross_mod_depth", 2.5)]);
    assert!(cm_reenable.iter().all(|s| s.is_finite() && s.abs() <= 2.0));

    assert!(
        med_fm_3op_us < FM_BUDGET_US && med_fm_4op_us < FM_BUDGET_US,
        "P1-3 FmSynthNode 8v median too slow: 3op={med_fm_3op_us:.2} µs, 4op_fb={med_fm_4op_us:.2} µs (budget < {FM_BUDGET_US:.1} µs)"
    );
}

#[test]
fn test_ml70b_p1_4_poly_synth_diode_korg35_and_piano_throughput_and_parity() {
    let _serial = BENCH_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let midi_8 = chord_note_ons(&CHORD_8_NOTES, CHORD_VELOCITY);
    let setup_poly_filter = |ftype: PolySynthFilterType| {
        let mut node = PolySynthNode::new(16);
        node.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
        node.set_parameter("filter_type", DataValue::Control(ftype.to_f32()));
        node.set_parameter("filter_env_amount", DataValue::Control(28.0));
        node.set_parameter("filter_decay", DataValue::Control(4.0));
        node.set_parameter("filter_sustain", DataValue::Control(0.30));
        node
    };
    let saw_filter_ov = [
        ("waveform", PolySynthPatch::Saw.to_f32()),
        ("cutoff", 1_400.0_f32),
        ("resonance", 0.65),
        ("timbre", 0.35),
        ("attack", 0.005),
        ("decay", 4.0),
        ("sustain", 0.85),
    ];
    let mut poly_diode = setup_poly_filter(PolySynthFilterType::Diode);
    let (med_diode_us, _, _, diode_rms) =
        measure_node_median_us(&mut poly_diode, &midi_8, &saw_filter_ov);

    let mut poly_korg35 = setup_poly_filter(PolySynthFilterType::Korg35);
    let (med_korg35_us, _, _, korg35_rms) =
        measure_node_median_us(&mut poly_korg35, &midi_8, &saw_filter_ov);

    let mut poly_piano = PolySynthNode::new(16);
    poly_piano.activate(f64::from(SAMPLE_RATE_48K), BENCH_FRAMES);
    let piano_ov = [
        ("waveform", PolySynthPatch::Piano.to_f32()),
        ("cutoff", 12_000.0_f32),
        ("resonance", 0.0),
        ("attack", 0.003),
        ("decay", 4.0),
        ("sustain", 0.60),
    ];
    let (med_piano_us, _, _, piano_rms) =
        measure_node_median_us(&mut poly_piano, &midi_8, &piano_ov);

    eprintln!(
        "[ML.70b P1-4 PolySynth 8v] #diode={med_diode_us:.2} µs (rms={diode_rms:.4}) | #korg35={med_korg35_us:.2} µs (rms={korg35_rms:.4}) | #piano={med_piano_us:.2} µs (rms={piano_rms:.4})"
    );
    assert!(diode_rms > 0.01 && korg35_rms > 0.01 && piano_rms > 0.01);

    // 2. Coefficient prewarp accuracy (`fast_tan_for_filter` vs exact `tan`) & SIMD-vs-scalar voice parity
    for &fc in &[80.0_f32, 440.0, 1_800.0, 6_000.0, 14_000.0] {
        let exact_tan =
            (core::f64::consts::PI * f64::from(fc) / f64::from(SAMPLE_RATE_48K)).tan() as f32;
        let d_coeffs =
            DiodeLadderCoeffs::from_normalized_resonance(fc, 0.7, 1.2, 0.25, SAMPLE_RATE_48K);
        let k_coeffs = Korg35Coeffs::from_normalized_resonance(fc, 0.7, 1.2, SAMPLE_RATE_48K);
        let k_rel_err = ((k_coeffs.g - exact_tan) / exact_tan).abs();
        let d_expected_g1 = exact_tan * 1.763_855_1;
        let d_rel_err = ((d_coeffs.g1 - d_expected_g1) / d_expected_g1).abs();
        assert!(
            k_rel_err < 1.5e-2 && d_rel_err < 1.5e-2,
            "P1-4 filter prewarp error too large at {fc} Hz: korg={k_rel_err:e}, diode={d_rel_err:e}"
        );
    }

    let ctx_mono = ProcessContext::new(SAMPLE_RATE_48K, 1, 0);
    let sr_f64 = f64::from(SAMPLE_RATE_48K);
    for ftype in [PolySynthFilterType::Diode, PolySynthFilterType::Korg35] {
        let make_voice = || {
            let mut v = OscillatorVoice::new(PolySynthPatch::Saw, 220.0, 0.9, SAMPLE_RATE_48K);
            v.filter_type = ftype;
            v.cutoff = 1_500.0;
            v.resonance = 0.65;
            v.filter_env_amount = 24.0;
            v.has_custom_filter_adsr = true;
            v.filter_attack = 0.005;
            v.filter_decay = 0.25;
            v.filter_sustain = 0.35;
            v.timbre = 0.30;
            v.timbre_smoother.reset(0.30);
            v
        };
        let (mut v_simd, mut v_scal) = (make_voice(), make_voice());
        let len = 8_192_usize;
        let (mut buf_simd, mut buf_scal) = (vec![0.0_f32; len], vec![0.0_f32; len]);
        v_simd.process(&mut buf_simd, 0, &ctx_mono, 0);
        for n in 0..len {
            v_scal.process(&mut buf_scal[n..=n], n as i64, &ctx_mono, 0);
        }
        let rms_delta_db = (rms_db(&buf_simd[512..]) - rms_db(&buf_scal[512..])).abs();
        assert!(
            rms_delta_db < 0.15,
            "P1-4 {ftype:?} SIMD vs scalar RMS diff {rms_delta_db:.4} dB >= 0.15 dB"
        );
        for h in 1..=6 {
            let hs = goertzel_amp_db(&buf_simd[2_048..], 220.0 * f64::from(h), sr_f64);
            let hr = goertzel_amp_db(&buf_scal[2_048..], 220.0 * f64::from(h), sr_f64);
            assert!(
                (hs - hr).abs() < 0.15,
                "P1-4 {ftype:?} H{h} spectral diff {:.4} dB >= 0.15 dB",
                (hs - hr).abs()
            );
        }
        let steady_max_diff = max_abs_diff(&buf_simd[6_144..], &buf_scal[6_144..]);
        assert!(
            steady_max_diff < 1.0e-3,
            "P1-4 {ftype:?} steady-state waveform diff {steady_max_diff:e} >= 1e-3"
        );
    }

    // 3. `#piano` cached partial weights + 8-sample multiplicative decay vs scalar `piano_scalar` parity
    for &(f0_hz, vel) in &[
        (65.41_f32, 0.75_f32),
        (261.63, 0.35),
        (261.63, 0.92),
        (1_046.5, 0.85),
    ] {
        let make_piano = || {
            let mut v = OscillatorVoice::new(PolySynthPatch::Piano, f0_hz, vel, SAMPLE_RATE_48K);
            v.pitch_drift = 0.0;
            v
        };
        let (mut p_simd, mut p_scal) = (make_piano(), make_piano());
        let len = 24_000_usize;
        let (mut buf_simd, mut buf_scal) = (vec![0.0_f32; len], vec![0.0_f32; len]);
        p_simd.process(&mut buf_simd, 0, &ctx_mono, 0);
        for n in 0..len {
            p_scal.process(&mut buf_scal[n..=n], n as i64, &ctx_mono, 0);
        }
        let max_diff = max_abs_diff(&buf_simd, &buf_scal);
        let spec_diff = (rms_db(&buf_simd[1_024..]) - rms_db(&buf_scal[1_024..])).abs();
        assert!(
            max_diff < 1.0e-3 && spec_diff < 0.10,
            "P1-4 #piano ({f0_hz} Hz, vel={vel}) SIMD vs scalar parity failed: max_diff={max_diff:e}, spec_diff={spec_diff:.4} dB"
        );
    }

    assert!(
        med_diode_us < POLY_DIODE_BUDGET_US,
        "P1-4 PolySynth 8v #diode median {med_diode_us:.2} µs >= {POLY_DIODE_BUDGET_US:.1} µs"
    );
    assert!(
        med_korg35_us < POLY_KORG35_BUDGET_US,
        "P1-4 PolySynth 8v #korg35 median {med_korg35_us:.2} µs >= {POLY_KORG35_BUDGET_US:.1} µs"
    );
    assert!(
        med_piano_us < POLY_PIANO_BUDGET_US,
        "P1-4 PolySynth 8v #piano median {med_piano_us:.2} µs >= {POLY_PIANO_BUDGET_US:.1} µs"
    );
}

#[test]
fn test_ml70b_p2_2_trig_hygiene_and_zero_rt_allocations() {
    let _serial = BENCH_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    // 1. VectorSynth equal-power law & fast_sin_norm/fast_cos_norm accuracy across 2D grid
    let mut max_energy_err = 0.0_f32;
    let mut max_gain_trig_err = 0.0_f32;
    for ix in -32..=32 {
        for iy in -32..=32 {
            let x = (ix as f32) / 32.0;
            let y = (iy as f32) / 32.0;
            let (ga, gb, gc, gd) = compute_vector_gains(x, y);
            let energy = ga * ga + gb * gb + gc * gc + gd * gd;
            max_energy_err = max_energy_err.max((energy - 1.0).abs());

            let u = f64::midpoint(f64::from(x), 1.0) * core::f64::consts::FRAC_PI_2;
            let v = f64::midpoint(f64::from(y), 1.0) * core::f64::consts::FRAC_PI_2;
            let ref_ga = (u.cos() * v.cos()) as f32;
            max_gain_trig_err = max_gain_trig_err.max((ga - ref_ga).abs());
        }
    }
    assert!(
        max_energy_err < 2.0e-5 && max_gain_trig_err < 2.0e-5,
        "P2-2 VectorSynth gain error: energy_err={max_energy_err:e}, trig_err={max_gain_trig_err:e}"
    );

    // 2. PhaseDistortionKernel accuracy across all 8 CZ waveforms
    for wf in [
        CZ_WAVE_SAW,
        CZ_WAVE_SQUARE,
        CZ_WAVE_PULSE,
        CZ_WAVE_DOUBLE_SINE,
        CZ_WAVE_RESO_SAW,
        CZ_WAVE_RESO_TRIANGLE,
        CZ_WAVE_RESO_TRAPEZOID,
        CZ_WAVE_SAW_PULSE,
    ] {
        for step in 0..256 {
            let p = (step as f32) / 256.0;
            let y = PhaseDistortionKernel::evaluate_sample(p, 0.33, wf, 0.65);
            assert!(
                y.is_finite() && y.abs() <= 1.001,
                "P2-2 PhaseDistortion wf={wf} p={p} out of bounds: {y}"
            );
        }
    }

    // 3. Subharmonic sine accuracy vs f64 sin(TAU * p)
    let mut max_sub_sin_err = 0.0_f32;
    for step in 0..1_024 {
        let p = (step as f32) / 1_024.0;
        let y = evaluate_sub_waveform_blep(p, 0.005, SUB_WAVE_SINE, 0.5);
        let exact = (core::f64::consts::TAU * f64::from(p)).sin() as f32;
        max_sub_sin_err = max_sub_sin_err.max((y - exact).abs());
    }
    assert!(
        max_sub_sin_err < 2.0e-5,
        "P2-2 Subharmonic SUB_WAVE_SINE error {max_sub_sin_err:e} >= 2e-5"
    );

    // 4. Zero RT heap allocations across all ML.70b hot paths
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    for (cnt, ch) in [(32, BENCH_CHANNELS), (16, 1)] {
        let bufs: Vec<_> = (0..cnt)
            .map(|_| pool.get_audio_buffer(BENCH_FRAMES, ch))
            .collect();
        for b in bufs {
            pool.return_audio_buffer(b);
        }
    }
    for mb in (0..8).map(|_| pool.get_midi_buffer()).collect::<Vec<_>>() {
        pool.return_midi_buffer(mb);
    }

    let ctx = ProcessContext::new(SAMPLE_RATE_48K, BENCH_CHANNELS, 0);
    let sr48 = f64::from(SAMPLE_RATE_48K);
    let (mut synth, mut fm) = (SynthNode::new(12), FmSynthNode::new(16));
    let (mut poly_d, mut poly_p) = (PolySynthNode::new(16), PolySynthNode::new(16));
    let (mut mtd, mut pd) = (MultiTapDelayNode::default(), PhaseDistortionNode::default());
    let (mut sub, mut vec_node) = (SubharmonicNode::default(), VectorSynthNode::default());
    for n in [
        &mut synth as &mut dyn GraphNode,
        &mut fm,
        &mut poly_d,
        &mut poly_p,
        &mut mtd,
        &mut pd,
        &mut sub,
        &mut vec_node,
    ] {
        n.activate(sr48, BENCH_FRAMES);
    }
    poly_d.set_parameter(
        "filter_type",
        DataValue::Control(PolySynthFilterType::Diode.to_f32()),
    );
    mtd.active_taps = 4;
    for (idx, t, g, p, st, r) in [
        (0, 0.25, 0.8, -0.7, 7.0, false),
        (1, 0.50, 0.7, 0.7, 0.0, true),
        (2, 0.75, 0.6, -0.4, -5.0, false),
        (3, 1.00, 0.5, 0.4, 0.0, false),
    ] {
        mtd.set_tap(idx, t, g, p, st, r);
    }

    let src_audio: Vec<f32> = (0..BENCH_FRAMES * 2)
        .map(|k| 0.25 * (k as f32 * 0.05).sin())
        .collect();
    let (midi_8, s_ref) = (
        chord_note_ons(&CHORD_8_NOTES, CHORD_VELOCITY),
        Some(src_audio.as_slice()),
    );
    let mut warm_run = |is_first: bool, cm_depth: f32| {
        let m = if is_first { midi_8.as_slice() } else { &[] };
        let s_ov = [("decay", 2.0)];
        let f_ov = [("cross_mod_depth", cm_depth)];
        let saw_ov = [
            ("waveform", PolySynthPatch::Saw.to_f32()),
            ("cutoff", 1_600.0),
        ];
        let pno_ov = [("waveform", PolySynthPatch::Piano.to_f32())];
        let mtd_ov = [("pattern", 7.0), ("mix", 0.5), ("spread", 0.8)];
        let pd_ov = [("waveform", CZ_WAVE_RESO_SAW as f32), ("dcw", 0.6)];
        let sub_ov = [("wave1", SUB_WAVE_SINE as f32)];
        let vec_ov = [("orbit_shape", 1.0), ("orbit_speed", 3.0)];
        let a4 = [s_ref; 4];
        let b_s = build_batch(&synth, &[], m, &s_ov, BENCH_FRAMES, 2, &mut pool);
        let b_f = build_batch(&fm, &[], m, &f_ov, BENCH_FRAMES, 2, &mut pool);
        let b_d = build_batch(&poly_d, &[], m, &saw_ov, BENCH_FRAMES, 2, &mut pool);
        let b_p = build_batch(&poly_p, &[], m, &pno_ov, BENCH_FRAMES, 2, &mut pool);
        let b_m = build_batch(&mtd, &[s_ref], &[], &mtd_ov, BENCH_FRAMES, 2, &mut pool);
        let b_z = build_batch(&pd, &[], &[], &pd_ov, BENCH_FRAMES, 2, &mut pool);
        let b_u = build_batch(&sub, &[], &[], &sub_ov, BENCH_FRAMES, 2, &mut pool);
        let b_v = build_batch(&vec_node, &a4, &[], &vec_ov, BENCH_FRAMES, 2, &mut pool);

        let rt_scope = RtAllocScope::enter();
        for (node_ref, batch) in [
            (&mut synth as &mut dyn GraphNode, b_s),
            (&mut fm, b_f),
            (&mut poly_d, b_d),
            (&mut poly_p, b_p),
            (&mut mtd, b_m),
            (&mut pd, b_z),
            (&mut sub, b_u),
            (&mut vec_node, b_v),
        ] {
            let mut out = node_ref.process_buffer(batch, BENCH_FRAMES, &mut pool, &ctx);
            let buf = out.take_audio(0, &mut pool).expect("audio out");
            assert!(
                buf.as_raw()[..BENCH_FRAMES * 2]
                    .iter()
                    .all(|s| s.is_finite())
            );
            pool.return_audio_buffer(buf);
        }
        let counts = RtAllocScope::counts();
        drop(rt_scope);
        counts
    };

    let _warmup_counts = warm_run(true, 0.0);
    let (allocs_cm0, deallocs_cm0) = warm_run(false, 0.0);
    let (allocs_cm1, deallocs_cm1) = warm_run(false, 1.5);
    assert_eq!(
        (allocs_cm0, deallocs_cm0, allocs_cm1, deallocs_cm1),
        (0, 0, 0, 0),
        "P2-2 zero-RT-allocation invariant violated: cm0=({allocs_cm0}, {deallocs_cm0}), cm1=({allocs_cm1}, {deallocs_cm1})"
    );
}
