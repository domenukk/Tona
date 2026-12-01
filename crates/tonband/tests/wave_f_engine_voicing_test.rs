//! Wave F1.A acoustic voicing, tuning, velocity, stereo width, nearest-zone fallback,
//! and click-free FX calibration integration suite for `tonband`.

use std::sync::Arc;

use tonband::{
    dsp::drums::{DEFAULT_PADS, DrumModel},
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
    modules::{
        additive::{AdditiveCommand, AdditiveNode},
        compressor::CompressorNode,
        distortion::DistortionNode,
        dj_remix_deck::DjRemixDeckNode,
        drum_machine::{
            DrumMachineNode, NOTE_CLAP, NOTE_CLOSED_HAT_1, NOTE_COWBELL, NOTE_CRASH, NOTE_KICK,
            NOTE_OPEN_HAT, NOTE_RIDE, NOTE_SNARE, NOTE_SPLASH, NOTE_TAMBOURINE, NOTE_TOM_1,
            NOTE_TOM_2, NOTE_TOM_3, NOTE_TOM_4, NOTE_TOM_5, NOTE_TOM_6,
        },
        fm::FmSynthNode,
        granular::GranularNode,
        howler::HowlerNode,
        overdrive::OverdriveNode,
        resonator::ResonatorNode,
        reverb::ReverbNode,
        synth::SynthNode,
        waveguide::WaveguideNode,
        wavetable::WavetableNode,
    },
};

const SAMPLE_RATE_HZ: f32 = 44_100.0;
const STEREO_CHANNELS: usize = 2;
const BLOCK_FRAMES: usize = 256;
const HALF_SECOND_BLOCKS: usize = 86; // 22,016 frames (~0.50 s)
const ONE_SECOND_BLOCKS: usize = 172; // 44,032 frames (~1.00 s)
const C4_MIDI_NOTE: u8 = 60;
const C2_MIDI_NOTE: u8 = 36;
const C4_FREQ_HZ: f32 = 261.625_55;
const VELOCITY_LOUD: f32 = 0.90;
const VELOCITY_SOFT: f32 = 0.25;
const MIN_VELOCITY_RANGE_DB: f32 = 7.5;
const MAX_TUNING_DRIFT_SYNTH_CENTS: f32 = 3.0;
const MAX_TUNING_DRIFT_GRANULAR_CENTS: f32 = 5.0;
const MIN_DBFS_FLOOR: f32 = -120.0;

const CANONICAL_PAD_NOTES: [u8; 16] = [
    NOTE_KICK,
    NOTE_SNARE,
    NOTE_CLOSED_HAT_1,
    NOTE_OPEN_HAT,
    NOTE_CLAP,
    NOTE_CRASH,
    NOTE_RIDE,
    NOTE_COWBELL,
    NOTE_TOM_1,
    NOTE_TOM_2,
    NOTE_TOM_3,
    NOTE_TOM_4,
    NOTE_TOM_5,
    NOTE_TOM_6,
    NOTE_TAMBOURINE,
    NOTE_SPLASH,
];

#[derive(Debug, Clone, Copy)]
struct StereoMetrics {
    peak_dbfs: f32,
    rms_dbfs: f32,
    max_delta: f32,
    width: f32,
    corr: f32,
    mid_rms_dbfs: f32,
}

fn measure_stereo(interleaved: &[f32]) -> StereoMetrics {
    let frames = interleaved.len() / STEREO_CHANNELS;
    if frames == 0 {
        return StereoMetrics {
            peak_dbfs: MIN_DBFS_FLOOR,
            rms_dbfs: MIN_DBFS_FLOOR,
            max_delta: 0.0,
            width: 0.0,
            corr: 1.0,
            mid_rms_dbfs: MIN_DBFS_FLOOR,
        };
    }
    let mut peak = 0.0_f32;
    let mut sum_sq = 0.0_f64;
    let mut mid_sq = 0.0_f64;
    let mut side_sq = 0.0_f64;
    let mut l_sq = 0.0_f64;
    let mut r_sq = 0.0_f64;
    let mut lr_dot = 0.0_f64;
    let mut max_delta = 0.0_f32;

    for f in 0..frames {
        let l = interleaved[f * 2];
        let r = interleaved[f * 2 + 1];
        assert!(
            l.is_finite() && r.is_finite(),
            "Non-finite sample at frame {f}"
        );
        peak = peak.max(l.abs()).max(r.abs());
        let lf = f64::from(l);
        let rf = f64::from(r);
        sum_sq += lf * lf + rf * rf;
        let m = f64::midpoint(lf, rf);
        let s = 0.5 * (lf - rf);
        mid_sq += m * m;
        side_sq += s * s;
        l_sq += lf * lf;
        r_sq += rf * rf;
        lr_dot += lf * rf;
        if f > 0 {
            let dl = (l - interleaved[(f - 1) * 2]).abs();
            let dr = (r - interleaved[(f - 1) * 2 + 1]).abs();
            max_delta = max_delta.max(dl).max(dr);
        }
    }

    let rms = ((sum_sq / (interleaved.len() as f64)).sqrt()) as f32;
    let mid_rms = ((mid_sq / (frames as f64)).sqrt()) as f32;
    let side_rms = ((side_sq / (frames as f64)).sqrt()) as f32;
    let to_db = |x: f32| -> f32 {
        if x > 1.0e-6 {
            20.0 * x.log10()
        } else {
            MIN_DBFS_FLOOR
        }
    };
    let denom = (l_sq * r_sq).sqrt();
    let corr = if denom > 1.0e-12 {
        (lr_dot / denom) as f32
    } else {
        1.0
    };
    let width = if mid_rms > 1.0e-9 {
        side_rms / mid_rms
    } else {
        0.0
    };
    StereoMetrics {
        peak_dbfs: to_db(peak),
        rms_dbfs: to_db(rms),
        max_delta,
        width,
        corr,
        mid_rms_dbfs: to_db(mid_rms),
    }
}

/// High-resolution (`0.1 cent` step) Hann-windowed DFT peak pitch detector around `target_hz`.
fn detect_fundamental_cents_offset(mono: &[f32], sample_rate: f32, target_hz: f32) -> f32 {
    let n = mono.len();
    assert!(
        n >= 4_096,
        "Need >= 4096 frames for sub-cent pitch resolution"
    );
    let inv_n = 1.0 / (n as f64);
    let mut best_cents = 0.0_f32;
    let mut best_power = -1.0_f64;

    for step in -800..=800_i32 {
        let cents = (step as f32) * 0.1;
        let probe_hz = f64::from(target_hz) * (f64::from(cents) / 1200.0).exp2();
        let omega = core::f64::consts::TAU * probe_hz / f64::from(sample_rate);
        let cos_w = omega.cos();
        let coeff = 2.0 * cos_w;
        let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
        for (i, &x) in mono.iter().enumerate() {
            let hann = 0.5 - 0.5 * (core::f64::consts::TAU * (i as f64) * inv_n).cos();
            let s0 = f64::from(x) * hann + coeff * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0);
        if power > best_power {
            best_power = power;
            best_cents = cents;
        }
    }
    best_cents
}

fn band_power_hann(mono: &[f32], sample_rate: f32, f_lo: f32, f_hi: f32, probes: usize) -> f64 {
    let n = mono.len().max(1);
    let inv_n = 1.0 / (n as f64);
    let mut total = 0.0_f64;
    for p in 0..probes {
        let frac = (p as f32) / ((probes.saturating_sub(1).max(1)) as f32);
        let hz = f_lo + frac * (f_hi - f_lo);
        let omega = core::f64::consts::TAU * f64::from(hz) / f64::from(sample_rate);
        let coeff = 2.0 * omega.cos();
        let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
        for (i, &x) in mono.iter().enumerate() {
            let w = 0.5 - 0.5 * (core::f64::consts::TAU * (i as f64) * inv_n).cos();
            let s0 = f64::from(x) * w + coeff * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        total += (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0);
    }
    total / (probes.max(1) as f64)
}

#[test]
fn test_drum_machine_16_pad_kit_balance_distinct_models_and_declicked_tambourine() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_HZ, STEREO_CHANNELS, u64::MAX);

    let mut seen_models = [false; DrumModel::COUNT];
    for pad_def in &DEFAULT_PADS {
        seen_models[pad_def.model as usize] = true;
    }

    let mut pad_metrics = [StereoMetrics {
        peak_dbfs: MIN_DBFS_FLOOR,
        rms_dbfs: MIN_DBFS_FLOOR,
        max_delta: 0.0,
        width: 0.0,
        corr: 1.0,
        mid_rms_dbfs: MIN_DBFS_FLOOR,
    }; 16];

    println!("\n=== DRUM MACHINE 16-PAD STUDIO KIT ===");
    for (pad_idx, &note) in CANONICAL_PAD_NOTES.iter().enumerate() {
        let mut dm = DrumMachineNode::new();
        dm.activate_impl(f64::from(SAMPLE_RATE_HZ), BLOCK_FRAMES);
        dm.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 9,
                note,
                velocity: 0.95,
            },
        });
        let mut pcm = Vec::with_capacity(ONE_SECOND_BLOCKS * BLOCK_FRAMES * STEREO_CHANNELS);
        for _ in 0..ONE_SECOND_BLOCKS {
            let out = dm.process_buffer(pool.get_data_batch(1), BLOCK_FRAMES, &mut pool, &ctx);
            let buf = out[0].as_audio().expect("drum audio");
            pcm.extend_from_slice(buf.as_raw());
            out.return_to_pool(&mut pool);
        }
        let m = measure_stereo(&pcm);
        pad_metrics[pad_idx] = m;
        println!(
            "Pad {:2} ({:<11} note {:2}): peak={:6.2} dBFS, rms={:6.2} dBFS, delta={:.4}, width={:.3}",
            pad_idx,
            DEFAULT_PADS[pad_idx].model.tag(),
            note,
            m.peak_dbfs,
            m.rms_dbfs,
            m.max_delta,
            m.width
        );
    }
    tonband::buffer_pool::set_allow_pool_expansion(false);

    for (model_idx, &present) in seen_models.iter().enumerate() {
        assert!(
            present,
            "DrumModel {:?} ({model_idx}) missing from DEFAULT_PADS",
            DrumModel::ALL[model_idx]
        );
    }
    assert_ne!(
        DEFAULT_PADS[15].model,
        DrumModel::Kick,
        "Pad 15 must not be a duplicate Kick"
    );
    for (pad_idx, m) in pad_metrics.iter().enumerate() {
        assert!(
            m.rms_dbfs > -40.0 && m.peak_dbfs < -0.05,
            "Pad {pad_idx} ({:?}) out of studio range: rms={:.2} dBFS, peak={:.2} dBFS",
            DEFAULT_PADS[pad_idx].model,
            m.rms_dbfs,
            m.peak_dbfs
        );
    }
    let kick_rms = pad_metrics[0].rms_dbfs;
    let closed_hat_rms = pad_metrics[2].rms_dbfs;
    let open_hat_rms = pad_metrics[3].rms_dbfs;
    assert!(
        (kick_rms - closed_hat_rms).abs() <= 10.0,
        "ClosedHat ({closed_hat_rms:.2} dBFS) must sit within 10 dB of Kick ({kick_rms:.2} dBFS)"
    );
    assert!(
        (kick_rms - open_hat_rms).abs() <= 10.0,
        "OpenHat ({open_hat_rms:.2} dBFS) must sit within 10 dB of Kick ({kick_rms:.2} dBFS)"
    );
    assert!(
        pad_metrics[14].max_delta < 0.38,
        "Tambourine max_delta ({:.4}) must be < 0.38 (click-free)",
        pad_metrics[14].max_delta
    );
}

#[test]
fn test_howler_and_remix_deck_velocity_sensitivity_and_immediate_trigger() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_HZ, STEREO_CHANNELS, u64::MAX);

    let render_howler_vel = |vel: f32, pool: &mut AudioBufferPool| -> StereoMetrics {
        let mut node = HowlerNode {
            unison: 3.0,
            timbre: 0.25,
            cutoff: 3_200.0,
            ..HowlerNode::default()
        };
        node.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: C4_MIDI_NOTE,
                velocity: vel,
            },
        });
        let mut pcm = Vec::with_capacity(HALF_SECOND_BLOCKS * BLOCK_FRAMES * STEREO_CHANNELS);
        for _ in 0..HALF_SECOND_BLOCKS {
            let out = node.process_buffer(DataBatch::default(), BLOCK_FRAMES, pool, &ctx);
            pcm.extend_from_slice(out[0].as_audio().expect("howler audio").as_raw());
            out.return_to_pool(pool);
        }
        measure_stereo(&pcm)
    };

    let h_soft = render_howler_vel(VELOCITY_SOFT, &mut pool);
    let h_loud = render_howler_vel(VELOCITY_LOUD, &mut pool);
    let howler_vel_db = h_loud.rms_dbfs - h_soft.rms_dbfs;
    println!(
        "Howler velocity: vel=0.25 -> {:.2} dBFS, vel=0.90 -> {:.2} dBFS (delta={:.2} dB), width={:.3}",
        h_soft.rms_dbfs, h_loud.rms_dbfs, howler_vel_db, h_loud.width
    );

    let mut transport = tonband::graph::Transport::default();
    transport.playing = true;
    transport.bpm = 120.0;
    transport.position_samples = 5_000; // Mid-beat, far from next bar boundary!
    let playing_ctx = ProcessContext {
        sample_rate: f64::from(SAMPLE_RATE_HZ),
        channels: STEREO_CHANNELS,
        transport: &transport,
        ..ProcessContext::default()
    };

    let slot_sample: Arc<Vec<f32>> = Arc::new(
        (0..22_050)
            .flat_map(|i| {
                let s =
                    0.7 * (core::f32::consts::TAU * C4_FREQ_HZ * (i as f32) / SAMPLE_RATE_HZ).sin();
                [s, s]
            })
            .collect(),
    );

    let render_remix_vel = |vel: f32, pool: &mut AudioBufferPool| -> (f32, StereoMetrics) {
        let mut deck = DjRemixDeckNode::default();
        deck.handle_message(GraphMessage::LoadSample {
            note: 36,
            data: Arc::clone(&slot_sample),
            sample_rate: Some(SAMPLE_RATE_HZ),
            channels: Some(2),
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        });
        let mut midi_buf = pool.get_midi_buffer();
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 36,
                velocity: vel,
            },
        });
        let mut pcm = Vec::with_capacity(40 * BLOCK_FRAMES * STEREO_CHANNELS);
        let mut block0_peak = 0.0_f32;
        for blk in 0..40 {
            let batch = if blk == 0 {
                DataBatch::new(vec![DataValue::Midi(midi_buf.clone())])
            } else {
                DataBatch::new(vec![DataValue::Midi(pool.get_midi_buffer())])
            };
            let out = deck.process_buffer(batch, BLOCK_FRAMES, pool, &playing_ctx);
            let raw = out[0].as_audio().expect("remix audio").as_raw();
            if blk == 0 {
                block0_peak = raw.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
            }
            pcm.extend_from_slice(raw);
            out.return_to_pool(pool);
        }
        pool.return_midi_buffer(midi_buf);
        (block0_peak, measure_stereo(&pcm))
    };

    let (b0_soft, r_soft) = render_remix_vel(VELOCITY_SOFT, &mut pool);
    let (b0_loud, r_loud) = render_remix_vel(VELOCITY_LOUD, &mut pool);
    let remix_vel_db = r_loud.rms_dbfs - r_soft.rms_dbfs;
    println!(
        "RemixDeck: block0_peak={:.4}, vel=0.25 -> {:.2} dBFS, vel=0.90 -> {:.2} dBFS (delta={:.2} dB)",
        b0_loud, r_soft.rms_dbfs, r_loud.rms_dbfs, remix_vel_db
    );
    tonband::buffer_pool::set_allow_pool_expansion(false);

    assert!(
        howler_vel_db >= MIN_VELOCITY_RANGE_DB,
        "Howler velocity range ({howler_vel_db:.2} dB) must be >= {MIN_VELOCITY_RANGE_DB} dB"
    );
    assert!(
        b0_soft > 0.05 && b0_loud > 0.10,
        "RemixDeck must trigger immediately on block 0 when transport is playing (got block0_peak={b0_loud})"
    );
    assert!(
        remix_vel_db >= MIN_VELOCITY_RANGE_DB,
        "RemixDeck velocity range ({remix_vel_db:.2} dB) must be >= {MIN_VELOCITY_RANGE_DB} dB"
    );
}

#[test]
fn test_c4_fundamental_tuning_accuracy_and_granular_nearest_zone_fallback() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_HZ, STEREO_CHANNELS, u64::MAX);

    // 1. Howler C4 across unison = 1, 2, 3, 4, 8
    let mut howler_tuning = Vec::new();
    for unison in [1.0_f32, 2.0, 3.0, 4.0, 8.0] {
        let mut howler = HowlerNode {
            unison,
            timbre: 0.25,
            ..HowlerNode::default()
        };
        howler.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: C4_MIDI_NOTE,
                velocity: 0.9,
            },
        });
        let mut pcm = Vec::with_capacity(ONE_SECOND_BLOCKS * BLOCK_FRAMES * STEREO_CHANNELS);
        for _ in 0..ONE_SECOND_BLOCKS {
            let out = howler.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
            pcm.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
            out.return_to_pool(&mut pool);
        }
        let left: Vec<f32> = pcm[2048..].iter().step_by(2).copied().collect();
        let mid: Vec<f32> = pcm[2048..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| f32::midpoint(p[0], p[1]))
            .collect();
        let cents_l = detect_fundamental_cents_offset(&left, SAMPLE_RATE_HZ, C4_FREQ_HZ);
        let cents_m = detect_fundamental_cents_offset(&mid, SAMPLE_RATE_HZ, C4_FREQ_HZ);
        println!("Howler C4 unison={unison}: left={cents_l:+.2}c, mid={cents_m:+.2}c");
        howler_tuning.push((unison, cents_l, cents_m));
    }

    // 2. Wavetable C4 across unison = 1, 2, 3, 4
    let mut wt_tuning = Vec::new();
    for unison in [1.0_f32, 2.0, 3.0, 4.0] {
        let mut wt = WavetableNode {
            morph: 0.38,
            param_morph: 0.38,
            unison,
            detune: 0.20,
            spread: 0.45,
            ..WavetableNode::default()
        };
        wt.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: C4_MIDI_NOTE,
                velocity: 0.9,
            },
        });
        let mut pcm = Vec::with_capacity(ONE_SECOND_BLOCKS * BLOCK_FRAMES * STEREO_CHANNELS);
        for _ in 0..ONE_SECOND_BLOCKS {
            let batch = wt.create_input_batch(&mut pool);
            let out = wt.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            pcm.extend_from_slice(out[0].as_audio().expect("wt audio").as_raw());
            out.return_to_pool(&mut pool);
        }
        let left: Vec<f32> = pcm[2048..].iter().step_by(2).copied().collect();
        let mid: Vec<f32> = pcm[2048..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| f32::midpoint(p[0], p[1]))
            .collect();
        let cents_l = detect_fundamental_cents_offset(&left, SAMPLE_RATE_HZ, C4_FREQ_HZ);
        let cents_m = detect_fundamental_cents_offset(&mid, SAMPLE_RATE_HZ, C4_FREQ_HZ);
        println!("Wavetable C4 unison={unison}: left={cents_l:+.2}c, mid={cents_m:+.2}c");
        wt_tuning.push((unison, cents_l, cents_m));
    }

    // 3. BasicSynth C4
    let mut basic = SynthNode::new(1);
    basic.activate_impl(f64::from(SAMPLE_RATE_HZ), BLOCK_FRAMES);
    basic.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: C4_MIDI_NOTE,
            velocity: 0.9,
        },
    });
    let mut basic_pcm = Vec::with_capacity(ONE_SECOND_BLOCKS * BLOCK_FRAMES * STEREO_CHANNELS);
    for _ in 0..ONE_SECOND_BLOCKS {
        let batch = basic.create_input_batch(&mut pool);
        let out = basic.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        basic_pcm.extend_from_slice(out[0].as_audio().expect("synth audio").as_raw());
        out.return_to_pool(&mut pool);
    }
    let basic_m = measure_stereo(&basic_pcm);
    let basic_mid: Vec<f32> = basic_pcm[2048..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| f32::midpoint(p[0], p[1]))
        .collect();
    let basic_cents = detect_fundamental_cents_offset(&basic_mid, SAMPLE_RATE_HZ, C4_FREQ_HZ);
    println!(
        "BasicSynth C4: tuning={basic_cents:+.2}c, rms={:.2} dBFS, peak={:.2} dBFS",
        basic_m.rms_dbfs, basic_m.peak_dbfs
    );

    // 4. Granular C4 tuning accuracy + nearest-zone fallback from note 36 -> note 60
    let c4_source: Arc<Vec<f32>> = Arc::new(
        (0..22_050)
            .flat_map(|i| {
                let s = 0.72
                    * (core::f32::consts::TAU * C4_FREQ_HZ * (i as f32) / SAMPLE_RATE_HZ).sin();
                [s, s]
            })
            .collect(),
    );
    let mut gran_c4 = GranularNode::default();
    gran_c4.activate_impl(f64::from(SAMPLE_RATE_HZ), BLOCK_FRAMES);
    gran_c4.handle_message(GraphMessage::LoadSample {
        note: C4_MIDI_NOTE,
        data: Arc::clone(&c4_source),
        sample_rate: None,
        channels: Some(2),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    gran_c4.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: C4_MIDI_NOTE,
            velocity: 0.9,
        },
    });
    let mut gran_pcm = Vec::with_capacity(ONE_SECOND_BLOCKS * BLOCK_FRAMES * STEREO_CHANNELS);
    for _ in 0..ONE_SECOND_BLOCKS {
        let batch = gran_c4.create_input_batch(&mut pool);
        let out = gran_c4.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        gran_pcm.extend_from_slice(out[0].as_audio().expect("gran audio").as_raw());
        out.return_to_pool(&mut pool);
    }
    let gran_mid: Vec<f32> = gran_pcm[2048..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| f32::midpoint(p[0], p[1]))
        .collect();
    let gran_cents = detect_fundamental_cents_offset(&gran_mid, SAMPLE_RATE_HZ, C4_FREQ_HZ);
    println!("Granular C4 (sample_rate=None @ 44.1k): tuning={gran_cents:+.2}c");

    // Also verify at 48 kHz when sample_rate=None!
    let ctx_48k = ProcessContext::new(48_000.0, STEREO_CHANNELS, u64::MAX);
    let c4_48k: Arc<Vec<f32>> = Arc::new(
        (0..24_000)
            .flat_map(|i| {
                let s = 0.72 * (core::f32::consts::TAU * C4_FREQ_HZ * (i as f32) / 48_000.0).sin();
                [s, s]
            })
            .collect(),
    );
    let mut gran_48 = GranularNode::default();
    gran_48.activate_impl(48_000.0, BLOCK_FRAMES);
    gran_48.handle_message(GraphMessage::LoadSample {
        note: C4_MIDI_NOTE,
        data: c4_48k,
        sample_rate: None,
        channels: Some(2),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    gran_48.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: C4_MIDI_NOTE,
            velocity: 0.9,
        },
    });
    let mut gran_48_pcm = Vec::with_capacity(ONE_SECOND_BLOCKS * BLOCK_FRAMES * STEREO_CHANNELS);
    for _ in 0..ONE_SECOND_BLOCKS {
        let batch = gran_48.create_input_batch(&mut pool);
        let out = gran_48.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx_48k);
        gran_48_pcm.extend_from_slice(out[0].as_audio().expect("gran 48k").as_raw());
        out.return_to_pool(&mut pool);
    }
    let gran_48_mid: Vec<f32> = gran_48_pcm[2048..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| f32::midpoint(p[0], p[1]))
        .collect();
    let gran_48_cents = detect_fundamental_cents_offset(&gran_48_mid, 48_000.0, C4_FREQ_HZ);
    println!("Granular C4 (sample_rate=None @ 48.0k): tuning={gran_48_cents:+.2}c");

    // Nearest-zone fallback: short 4,096-frame .smp pad loaded ONLY at note 36, triggered at note 60!
    let short_pad36: Arc<Vec<f32>> = Arc::new(
        (0..4_096)
            .flat_map(|i| {
                let s =
                    0.75 * (core::f32::consts::TAU * 130.8128 * (i as f32) / SAMPLE_RATE_HZ).sin();
                [s, s]
            })
            .collect(),
    );
    let mut gran_fallback = GranularNode::default();
    gran_fallback.set_parameter("position", DataValue::Control(0.55));
    gran_fallback.activate_impl(f64::from(SAMPLE_RATE_HZ), BLOCK_FRAMES);
    gran_fallback.handle_message(GraphMessage::LoadSample {
        note: C2_MIDI_NOTE,
        data: short_pad36,
        sample_rate: Some(SAMPLE_RATE_HZ),
        channels: Some(2),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    gran_fallback.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: C4_MIDI_NOTE,
            velocity: 0.9,
        },
    });
    let mut fb_pcm = Vec::with_capacity(HALF_SECOND_BLOCKS * BLOCK_FRAMES * STEREO_CHANNELS);
    for _ in 0..HALF_SECOND_BLOCKS {
        let batch = gran_fallback.create_input_batch(&mut pool);
        let out = gran_fallback.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        fb_pcm.extend_from_slice(out[0].as_audio().expect("gran fallback").as_raw());
        out.return_to_pool(&mut pool);
    }
    let fb_m = measure_stereo(&fb_pcm);
    println!(
        "Granular fallback (note 36 -> 60, 4096f @ pos=0.55): rms={:.2} dBFS, peak={:.2} dBFS",
        fb_m.rms_dbfs, fb_m.peak_dbfs
    );
    tonband::buffer_pool::set_allow_pool_expansion(false);

    for (unison, cents_l, cents_m) in howler_tuning {
        assert!(
            cents_l.abs() <= MAX_TUNING_DRIFT_SYNTH_CENTS
                && cents_m.abs() <= MAX_TUNING_DRIFT_SYNTH_CENTS,
            "Howler unison={unison} drifted > ±3c: left={cents_l:+.2}c, mid={cents_m:+.2}c"
        );
    }
    for (unison, cents_l, cents_m) in wt_tuning {
        assert!(
            cents_l.abs() <= MAX_TUNING_DRIFT_SYNTH_CENTS
                && cents_m.abs() <= MAX_TUNING_DRIFT_SYNTH_CENTS,
            "Wavetable unison={unison} drifted > ±3c: left={cents_l:+.2}c, mid={cents_m:+.2}c"
        );
    }
    assert!(
        basic_cents.abs() <= MAX_TUNING_DRIFT_SYNTH_CENTS,
        "BasicSynth C4 drifted > ±3c: {basic_cents:+.2}c"
    );

    assert!(
        gran_cents.abs() <= MAX_TUNING_DRIFT_GRANULAR_CENTS
            && gran_48_cents.abs() <= MAX_TUNING_DRIFT_GRANULAR_CENTS,
        "Granular C4 drifted > ±5c: 44.1k={gran_cents:+.2}c, 48k={gran_48_cents:+.2}c"
    );
    assert!(
        fb_m.rms_dbfs > -28.0,
        "Granular nearest-zone fallback (36 -> 60) must never be silent, got {:.2} dBFS",
        fb_m.rms_dbfs
    );
}

#[test]
fn test_stereo_width_mono_compatibility_and_additive_harmonic_brightness() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx_st = ProcessContext::new(SAMPLE_RATE_HZ, STEREO_CHANNELS, u64::MAX);
    let ctx_mo = ProcessContext::new(SAMPLE_RATE_HZ, 1, u64::MAX);

    // 1. FmSynth default stereo width & mono-sum safety (+ < 150 Hz mono safety)
    let render_fm = |note: u8, spread: Option<f32>, pool: &mut AudioBufferPool| -> StereoMetrics {
        let mut fm = FmSynthNode::new(1);
        if let Some(sp) = spread {
            fm.set_parameter("stereo_spread", DataValue::Control(sp));
        }
        fm.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.9,
            },
        });
        let mut pcm = Vec::with_capacity(HALF_SECOND_BLOCKS * BLOCK_FRAMES * STEREO_CHANNELS);
        for _ in 0..HALF_SECOND_BLOCKS {
            let mut inp = pool.get_data_batch(1);
            inp.0
                .as_vec_mut()
                .push(DataValue::Midi(pool.get_midi_buffer()));
            let out = fm.process_buffer(inp, BLOCK_FRAMES, pool, &ctx_st);
            pcm.extend_from_slice(out[0].as_audio().expect("fm audio").as_raw());
            out.return_to_pool(pool);
        }
        measure_stereo(&pcm)
    };
    let fm_default = render_fm(C4_MIDI_NOTE, None, &mut pool);
    let fm_mono_ref = render_fm(C4_MIDI_NOTE, Some(0.0), &mut pool);
    let fm_bass = render_fm(C2_MIDI_NOTE, None, &mut pool);
    let fm_mono_delta = (fm_default.mid_rms_dbfs - fm_mono_ref.mid_rms_dbfs).abs();
    println!(
        "FmSynth: C4 width={:.3}, mono_delta={:.3} dB, C2(65Hz) width={:.3}",
        fm_default.width, fm_mono_delta, fm_bass.width
    );

    // 2. Waveguide stereo width, mono compatibility & output calibration
    let mut wg = WaveguideNode::default();
    wg.activate_impl(f64::from(SAMPLE_RATE_HZ), BLOCK_FRAMES);
    wg.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: C4_MIDI_NOTE,
            velocity: 0.9,
        },
    });
    let mut wg_pcm = Vec::with_capacity(HALF_SECOND_BLOCKS * BLOCK_FRAMES * STEREO_CHANNELS);
    for _ in 0..HALF_SECOND_BLOCKS {
        let in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
        let out = wg.process_buffer(
            DataBatch::new(vec![DataValue::Audio(in_buf)]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx_st,
        );
        wg_pcm.extend_from_slice(out[0].as_audio().expect("wg audio").as_raw());
        out.return_to_pool(&mut pool);
    }
    let wg_m = measure_stereo(&wg_pcm);
    println!(
        "Waveguide: rms={:.2} dBFS, peak={:.2} dBFS, width={:.3}, corr={:.3}",
        wg_m.rms_dbfs, wg_m.peak_dbfs, wg_m.width, wg_m.corr
    );

    // 3. Resonator stereo width, mono-sum delta & output calibration
    let mut res_st = ResonatorNode::default();
    res_st.activate_impl(f64::from(SAMPLE_RATE_HZ), BLOCK_FRAMES);
    res_st.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: C4_MIDI_NOTE,
            velocity: 0.9,
        },
    });
    let mut res_mo = ResonatorNode::default();
    res_mo.activate_impl(f64::from(SAMPLE_RATE_HZ), BLOCK_FRAMES);
    res_mo.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: C4_MIDI_NOTE,
            velocity: 0.9,
        },
    });
    let mut res_pcm = Vec::with_capacity(HALF_SECOND_BLOCKS * BLOCK_FRAMES * STEREO_CHANNELS);
    let mut res_mo_sq = 0.0_f64;
    for _ in 0..HALF_SECOND_BLOCKS {
        let in_st = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
        let out_st = res_st.process_buffer(
            DataBatch::new(vec![DataValue::Audio(in_st)]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx_st,
        );
        res_pcm.extend_from_slice(out_st[0].as_audio().expect("res st").as_raw());
        out_st.return_to_pool(&mut pool);

        let in_mo = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 1);
        let out_mo = res_mo.process_buffer(
            DataBatch::new(vec![DataValue::Audio(in_mo)]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx_mo,
        );
        for &s in out_mo[0].as_audio().expect("res mo").as_raw() {
            res_mo_sq += f64::from(s) * f64::from(s);
        }
        out_mo.return_to_pool(&mut pool);
    }
    let res_m = measure_stereo(&res_pcm);
    let res_mo_rms = ((res_mo_sq / ((HALF_SECOND_BLOCKS * BLOCK_FRAMES) as f64)).sqrt()) as f32;
    let res_mo_db = 20.0 * res_mo_rms.max(1.0e-6).log10();
    let res_mono_delta = (res_m.mid_rms_dbfs - res_mo_db).abs();
    println!(
        "Resonator: rms={:.2} dBFS, peak={:.2} dBFS, width={:.3}, mono_delta={:.3} dB",
        res_m.rms_dbfs, res_m.peak_dbfs, res_m.width, res_mono_delta
    );

    // 4. Additive harmonic presence (1/h SetMagnitudes + default tilt) & spread=0.45 stereo width
    let mut saw_mags = vec![0.0_f32; 512];
    for (h, slot) in saw_mags.iter_mut().enumerate().take(13).skip(1) {
        *slot = 1.0 / (h as f32);
    }
    let render_additive = |spread: f32, pool: &mut AudioBufferPool| -> Vec<f32> {
        let mut add = AdditiveNode::default();
        add.handle_message(GraphMessage::Custom(Arc::new(
            AdditiveCommand::SetMagnitudes(saw_mags.clone()),
        )));
        add.set_parameter("fund", DataValue::Control(0.999));
        add.set_parameter("spread", DataValue::Control(spread));
        add.set_parameter("shimmer", DataValue::Control(0.15));
        add.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: C4_MIDI_NOTE,
                velocity: 0.9,
            },
        });
        let mut pcm = Vec::with_capacity(HALF_SECOND_BLOCKS * BLOCK_FRAMES * STEREO_CHANNELS);
        for _ in 0..HALF_SECOND_BLOCKS {
            let out = add.process_buffer(DataBatch::default(), BLOCK_FRAMES, pool, &ctx_st);
            pcm.extend_from_slice(out[0].as_audio().expect("add audio").as_raw());
            out.return_to_pool(pool);
        }
        pcm
    };
    let add_st_pcm = render_additive(0.45, &mut pool);
    let add_mo_pcm = render_additive(0.0, &mut pool);
    let add_st_m = measure_stereo(&add_st_pcm);
    let add_mo_m = measure_stereo(&add_mo_pcm);
    let add_mono_delta = (add_st_m.mid_rms_dbfs - add_mo_m.mid_rms_dbfs).abs();
    let add_mid: Vec<f32> = add_st_pcm[2048..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| f32::midpoint(p[0], p[1]))
        .collect();
    let p_1k = band_power_hann(
        &add_mid,
        SAMPLE_RATE_HZ,
        C4_FREQ_HZ * 3.0,
        C4_FREQ_HZ * 5.0,
        5,
    );
    let p_3k = band_power_hann(
        &add_mid,
        SAMPLE_RATE_HZ,
        C4_FREQ_HZ * 8.0,
        C4_FREQ_HZ * 12.0,
        5,
    );
    let upper_drop_db_per_oct = 10.0 * (p_3k.max(1e-18) / p_1k.max(1e-18)).log10() / 1.32;
    println!(
        "Additive: width@0.45={:.3}, mono_delta={:.3} dB, upper_slope={:.2} dB/oct",
        add_st_m.width, add_mono_delta, upper_drop_db_per_oct
    );

    // 5. Howler stereo width & mono-sum safety
    let render_howler = |unison: f32, pool: &mut AudioBufferPool| -> StereoMetrics {
        let mut h = HowlerNode {
            unison,
            timbre: 0.35,
            ..HowlerNode::default()
        };
        h.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: C4_MIDI_NOTE,
                velocity: 0.9,
            },
        });
        let mut pcm = Vec::with_capacity(HALF_SECOND_BLOCKS * BLOCK_FRAMES * STEREO_CHANNELS);
        for _ in 0..HALF_SECOND_BLOCKS {
            let out = h.process_buffer(DataBatch::default(), BLOCK_FRAMES, pool, &ctx_st);
            pcm.extend_from_slice(out[0].as_audio().expect("howler").as_raw());
            out.return_to_pool(pool);
        }
        measure_stereo(&pcm)
    };
    let howler_st = render_howler(3.0, &mut pool);
    let howler_mo = render_howler(1.0, &mut pool);
    let howler_mono_delta = (howler_st.mid_rms_dbfs - howler_mo.mid_rms_dbfs).abs();
    println!(
        "Howler stereo: width@unison3={:.3}, mono_delta={:.2} dB",
        howler_st.width, howler_mono_delta
    );
    tonband::buffer_pool::set_allow_pool_expansion(false);

    assert!(
        fm_default.width >= 0.18,
        "FmSynth width ({:.3}) must be >= 0.18",
        fm_default.width
    );
    assert!(
        fm_mono_delta < 0.6,
        "FmSynth mono-sum delta ({fm_mono_delta:.3} dB) must be < 0.6 dB"
    );
    assert!(
        fm_bass.width < 0.10,
        "FmSynth <150Hz bass must stay mono-tight, got width={:.3}",
        fm_bass.width
    );
    assert!(
        wg_m.width >= 0.18 && wg_m.corr > 0.35,
        "Waveguide width ({:.3}) must be >= 0.18",
        wg_m.width
    );
    assert!(
        res_m.width >= 0.20 && res_mono_delta < 0.6,
        "Resonator width ({:.3}) >= 0.20 & mono_delta ({res_mono_delta:.3}) < 0.6 dB",
        res_m.width
    );
    assert!(
        add_st_m.width >= 0.25 && add_mono_delta < 0.6,
        "Additive width ({:.3}) >= 0.25 & mono_delta ({add_mono_delta:.3}) < 0.6 dB",
        add_st_m.width
    );
    assert!(
        upper_drop_db_per_oct > -14.0,
        "Additive default tilt must preserve rich upper harmonics (> -14 dB/oct, got {upper_drop_db_per_oct:.2} dB/oct)"
    );
    assert!(
        howler_st.width >= 0.22 && howler_mono_delta <= 1.0,
        "Howler width ({:.3}) >= 0.22 & mono_delta ({howler_mono_delta:.2}) <= 1.0 dB",
        howler_st.width
    );
}

#[test]
fn test_fx_defaults_click_free_gain_matched_and_aux_reverb_lush() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_HZ, STEREO_CHANNELS, u64::MAX);

    // -20 dBFS RMS musical test signal (including cosine onset to stress cold-start click behavior
    // and rhythmic 10 dB crest envelopes to stress CompressorNode!)
    let total_frames = HALF_SECOND_BLOCKS * BLOCK_FRAMES;
    let mut dry_signal = Vec::with_capacity(total_frames * STEREO_CHANNELS);
    for f in 0..total_frames {
        let t = (f as f32) / SAMPLE_RATE_HZ;
        let beat_env = 0.45 + 1.35 * (-(t % 0.125) * 24.0).exp();
        let ramp = ((f as f32) / 64.0).min(1.0);
        let wave = (core::f32::consts::TAU * 220.0 * t).sin() * 0.72
            + (core::f32::consts::TAU * 440.0 * t + 0.4).sin() * 0.28;
        let s = wave * beat_env * ramp * 0.195; // ~ -20.0 dBFS RMS
        dry_signal.push(s);
        dry_signal.push(s);
    }
    let dry_m = measure_stereo(&dry_signal);

    let run_fx = |node: &mut dyn GraphNode, pool: &mut AudioBufferPool| -> StereoMetrics {
        let mut out_pcm = Vec::with_capacity(dry_signal.len());
        for blk in 0..HALF_SECOND_BLOCKS {
            let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
            let start = blk * BLOCK_FRAMES * STEREO_CHANNELS;
            let end = start + BLOCK_FRAMES * STEREO_CHANNELS;
            in_buf.as_raw_mut().copy_from_slice(&dry_signal[start..end]);
            let out = node.process_buffer(
                DataBatch::new(vec![DataValue::Audio(in_buf)]),
                BLOCK_FRAMES,
                pool,
                &ctx,
            );
            out_pcm.extend_from_slice(out[0].as_audio().expect("fx out").as_raw());
            out.return_to_pool(pool);
        }
        measure_stereo(&out_pcm)
    };

    let mut dist = DistortionNode::default();
    let dist_m = run_fx(&mut dist, &mut pool);
    let mut od = OverdriveNode::default();
    let od_m = run_fx(&mut od, &mut pool);
    let mut comp = CompressorNode::default();
    let comp_m = run_fx(&mut comp, &mut pool);
    let mut rev_wet = ReverbNode {
        mix: 1.0,
        ..ReverbNode::default()
    };
    let rev_m = run_fx(&mut rev_wet, &mut pool);

    let dist_delta = dist_m.rms_dbfs - dry_m.rms_dbfs;
    let od_delta = od_m.rms_dbfs - dry_m.rms_dbfs;
    let comp_delta = comp_m.rms_dbfs - dry_m.rms_dbfs;
    let rev_delta = rev_m.rms_dbfs - dry_m.rms_dbfs;

    println!(
        "FX on {:.2} dBFS dry:\n  Distortion: {:.2} dBFS ({:+.2} dB), max_delta={:.4}\n  Overdrive:  {:.2} dBFS ({:+.2} dB), max_delta={:.4}\n  Compressor: {:.2} dBFS ({:+.2} dB), max_delta={:.4}\n  ReverbWet:  {:.2} dBFS ({:+.2} dB), width={:.3}",
        dry_m.rms_dbfs,
        dist_m.rms_dbfs,
        dist_delta,
        dist_m.max_delta,
        od_m.rms_dbfs,
        od_delta,
        od_m.max_delta,
        comp_m.rms_dbfs,
        comp_delta,
        comp_m.max_delta,
        rev_m.rms_dbfs,
        rev_delta,
        rev_m.width
    );
    tonband::buffer_pool::set_allow_pool_expansion(false);

    assert!(
        (-4.0..=4.5).contains(&dist_delta) && dist_m.max_delta < 0.45,
        "Distortion default loudness jump ({dist_delta:+.2} dB) must sit in [-4, +4.5] dB with max_delta < 0.45 (got {:.4})",
        dist_m.max_delta
    );
    assert!(
        (-4.0..=4.5).contains(&od_delta) && od_m.max_delta < 0.45,
        "Overdrive default loudness jump ({od_delta:+.2} dB) must sit in [-4, +4.5] dB with max_delta < 0.45 (got {:.4})",
        od_m.max_delta
    );
    assert!(
        comp_delta > -4.5 && comp_delta < 4.5,
        "Compressor default loudness delta ({comp_delta:+.2} dB) must stay > -4.5 dB"
    );
    assert!(
        rev_m.rms_dbfs > dry_m.rms_dbfs - 9.5 && rev_m.width >= 0.25 && rev_m.peak_dbfs < -0.5,
        "Aux-wet Reverb must be lush, audible, and stereo: rms={:.2} dBFS, width={:.3}",
        rev_m.rms_dbfs,
        rev_m.width
    );
}
