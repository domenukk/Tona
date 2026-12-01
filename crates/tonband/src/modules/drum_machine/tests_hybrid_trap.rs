use alloc::vec::Vec;

use super::*;
use crate::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataValue, ProcessContext, node::GraphNode},
};

const SR_48K: f32 = 48_000.0;
const STEREO_CH: usize = 2;
const BLOCK_256: usize = 256;
const VEL_GHOST: f32 = 0.52;
const VEL_ACCENT: f32 = 0.84;

fn render_single_pad_hit(
    dm: &mut DrumMachineNode,
    pool: &mut AudioBufferPool,
    note: u8,
    velocity: f32,
    blocks: usize,
) -> Vec<f32> {
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);
    dm.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 9,
            note,
            velocity,
        },
    });
    let mut out_pcm = Vec::with_capacity(blocks * BLOCK_256 * STEREO_CH);
    for _ in 0..blocks {
        let batch = dm.process_buffer(pool.get_data_batch(1), BLOCK_256, pool, &ctx);
        let Some(DataValue::Audio(buf)) = batch.get(0) else {
            panic!("Expected DrumMachine stereo output buffer");
        };
        out_pcm.extend_from_slice(buf.as_raw());
        batch.return_to_pool(pool);
    }
    out_pcm
}

fn hf_derivative_ratio_left(interleaved_stereo: &[f32], max_frames: usize) -> f64 {
    let frames = (interleaved_stereo.len() / STEREO_CH).min(max_frames);
    let mut d1_sq = 0.0_f64;
    let mut tot_sq = 0.0_f64;
    let mut prev = 0.0_f32;
    for f in 0..frames {
        let s = interleaved_stereo[f * STEREO_CH];
        let d = f64::from(s - prev);
        d1_sq += d * d;
        tot_sq += f64::from(s) * f64::from(s);
        prev = s;
    }
    d1_sq / tot_sq.max(1.0e-18)
}

#[test]
fn test_velocity_couples_to_metallic_and_membrane_timbre_and_decay() {
    const MIN_METALLIC_HF_RISE: f64 = 1.06;
    const TAIL_START_FRAME: usize = 1_200;
    const HIT_BLOCKS: usize = 24;

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    for &note in &[
        NOTE_CLOSED_HAT_1,
        NOTE_OPEN_HAT,
        NOTE_CLAP,
        NOTE_RIDE,
        NOTE_COWBELL,
    ] {
        let mut dm_soft = DrumMachineNode::new();
        let mut dm_loud = DrumMachineNode::new();
        dm_soft.activate_impl(f64::from(SR_48K), BLOCK_256);
        dm_loud.activate_impl(f64::from(SR_48K), BLOCK_256);
        dm_soft.set_parameter_impl("spread", DataValue::Control(0.0));
        dm_loud.set_parameter_impl("spread", DataValue::Control(0.0));

        let pcm_soft = render_single_pad_hit(&mut dm_soft, &mut pool, note, VEL_GHOST, HIT_BLOCKS);
        let pcm_loud = render_single_pad_hit(&mut dm_loud, &mut pool, note, VEL_ACCENT, HIT_BLOCKS);

        let hf_soft = hf_derivative_ratio_left(&pcm_soft, 2_048);
        let hf_loud = hf_derivative_ratio_left(&pcm_loud, 2_048);
        assert!(
            hf_loud >= hf_soft * MIN_METALLIC_HF_RISE,
            "Note {note} velocity @0.84 must be measurably brighter than @0.52: hf_loud={hf_loud:.4} vs hf_soft={hf_soft:.4}"
        );
    }

    // Verify decay tail ratio at @0.84 > @0.52 on closed hat
    let mut dm_soft = DrumMachineNode::new();
    let mut dm_loud = DrumMachineNode::new();
    dm_soft.activate_impl(f64::from(SR_48K), BLOCK_256);
    dm_loud.activate_impl(f64::from(SR_48K), BLOCK_256);
    let pcm_soft = render_single_pad_hit(
        &mut dm_soft,
        &mut pool,
        NOTE_CLOSED_HAT_1,
        VEL_GHOST,
        HIT_BLOCKS,
    );
    let pcm_loud = render_single_pad_hit(
        &mut dm_loud,
        &mut pool,
        NOTE_CLOSED_HAT_1,
        VEL_ACCENT,
        HIT_BLOCKS,
    );

    let tail_ratio = |pcm: &[f32]| -> f64 {
        let frames = pcm.len() / STEREO_CH;
        let head: f64 = (0..TAIL_START_FRAME)
            .map(|f| f64::from(pcm[f * STEREO_CH]).powi(2))
            .sum();
        let tail: f64 = (TAIL_START_FRAME..frames)
            .map(|f| f64::from(pcm[f * STEREO_CH]).powi(2))
            .sum();
        tail / head.max(1.0e-18)
    };
    assert!(
        tail_ratio(&pcm_loud) > tail_ratio(&pcm_soft) * 1.04,
        "Higher velocity (@0.84) must sustain longer than ghost note (@0.52)"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_clap_spread_creates_mono_compatible_stereo_width() {
    const CENTER_CLAP_PAN_OFFSET: f32 = 0.18;
    const SPREAD_AMOUNT: f32 = 0.54;
    const HIT_BLOCKS: usize = 48;
    const MIN_SIDE_TO_MID_RATIO: f64 = 0.08;
    const MIN_MONO_SAFE_CORR: f64 = 0.45;
    const MAX_CORR_FOR_TRUE_STEREO: f64 = 0.985;
    const MAX_MONO_FOLD_LOSS_DB: f64 = 0.25;

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let mut dm_mono = DrumMachineNode::new();
    dm_mono.activate_impl(f64::from(SR_48K), BLOCK_256);
    dm_mono.set_parameter_impl("spread", DataValue::Control(0.0));
    let pcm_mono = render_single_pad_hit(&mut dm_mono, &mut pool, NOTE_CLAP, 0.95, HIT_BLOCKS);

    let mut dm_wide = DrumMachineNode::new();
    dm_wide.activate_impl(f64::from(SR_48K), BLOCK_256);
    dm_wide.set_parameter_impl("spread", DataValue::Control(SPREAD_AMOUNT));
    // Cancel the kit pan offset (-0.18 * 0.54) so pure stereo decorrelation is measured around center
    dm_wide.set_parameter_impl(
        "pad4_pan",
        DataValue::Control(CENTER_CLAP_PAN_OFFSET * SPREAD_AMOUNT),
    );
    let pcm_wide = render_single_pad_hit(&mut dm_wide, &mut pool, NOTE_CLAP, 0.95, HIT_BLOCKS);

    let frames = pcm_wide.len() / STEREO_CH;
    let (mut mid_sq, mut side_sq, mut mono_ref_sq) = (0.0_f64, 0.0_f64, 0.0_f64);
    let (mut l_sq, mut r_sq, mut lr_dot) = (0.0_f64, 0.0_f64, 0.0_f64);
    for f in 0..frames {
        let l = f64::from(pcm_wide[f * STEREO_CH]);
        let r = f64::from(pcm_wide[f * STEREO_CH + 1]);
        let m = f64::midpoint(l, r);
        let s = 0.5 * (l - r);
        let m_ref = f64::midpoint(
            f64::from(pcm_mono[f * STEREO_CH]),
            f64::from(pcm_mono[f * STEREO_CH + 1]),
        );
        mid_sq += m * m;
        side_sq += s * s;
        mono_ref_sq += m_ref * m_ref;
        l_sq += l * l;
        r_sq += r * r;
        lr_dot += l * r;
    }
    let side_mid_ratio = (side_sq / mid_sq.max(1.0e-18)).sqrt();
    let corr = lr_dot / (l_sq * r_sq).sqrt().max(1.0e-18);
    let mono_loss_db = (10.0 * libm::log10(mid_sq / mono_ref_sq.max(1.0e-18))).abs();

    assert!(
        side_mid_ratio >= MIN_SIDE_TO_MID_RATIO,
        "Clap spread=0.54 must create true stereo Side energy (got Side/Mid={side_mid_ratio:.4})"
    );
    assert!(
        (MIN_MONO_SAFE_CORR..=MAX_CORR_FOR_TRUE_STEREO).contains(&corr),
        "Clap L/R correlation {corr:.4} must sit in [{MIN_MONO_SAFE_CORR}, {MAX_CORR_FOR_TRUE_STEREO}]"
    );
    assert!(
        mono_loss_db <= MAX_MONO_FOLD_LOSS_DB,
        "Clap stereo spread must fold to mono with <= {MAX_MONO_FOLD_LOSS_DB} dB loss, got {mono_loss_db:.3} dB"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_default_hat_choke_native_drive_seed_and_100_hit_random_velocity_cleanliness() {
    const RANDOM_HITS: usize = 100;
    const HIT_STRIDE_FRAMES: usize = 2_400; // 50 ms (32nd-note @ 150 BPM)
    const DENORMAL_FLOOR: f32 = 1.0e-38;
    const VOICES_TO_STRESS: [u8; 8] = [
        NOTE_KICK,
        NOTE_SNARE,
        NOTE_CLAP,
        NOTE_CLOSED_HAT_1,
        NOTE_OPEN_HAT,
        NOTE_RIDE,
        NOTE_CRASH,
        NOTE_COWBELL,
    ];

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);

    // 1. Default closed/open hat choke group on fresh DrumMachineNode
    let mut dm_choke = DrumMachineNode::new();
    dm_choke.activate_impl(f64::from(SR_48K), BLOCK_256);
    dm_choke.trigger_note(NOTE_OPEN_HAT, 0.9, 0);
    dm_choke.trigger_note(NOTE_CLOSED_HAT_1, 0.9, 0);
    assert_eq!(
        dm_choke.voices[0].0.amp_env().state,
        crate::dsp::envelope::EnvelopeState::Release,
        "Fresh DrumMachineNode must choke OpenHat automatically when ClosedHat triggers"
    );

    // 2. Native `drive` and `seed` parameter round-trip + deterministic seed differentiation
    assert_eq!(
        dm_choke
            .get_parameter_impl("drive")
            .and_then(|v| v.as_control()),
        Some(0.0),
        "DrumMachineNode must expose native `drive` parameter defaulting to 0.0"
    );
    assert_eq!(
        dm_choke
            .get_parameter_impl("seed")
            .and_then(|v| v.as_control()),
        Some(0.0),
        "DrumMachineNode must expose native `seed` parameter defaulting to 0.0"
    );

    let mut dm_seed_a = DrumMachineNode::new();
    let mut dm_seed_b = DrumMachineNode::new();
    for (dm, s) in [(&mut dm_seed_a, 150.0_f32), (&mut dm_seed_b, 999.0_f32)] {
        dm.activate_impl(f64::from(SR_48K), BLOCK_256);
        dm.set_parameter_impl("analog_drift", DataValue::Control(0.35));
        dm.set_parameter_impl("seed", DataValue::Control(s));
    }
    let hit_a1 = render_single_pad_hit(&mut dm_seed_a, &mut pool, NOTE_CLOSED_HAT_1, 0.84, 8);
    let hit_b1 = render_single_pad_hit(&mut dm_seed_b, &mut pool, NOTE_CLOSED_HAT_1, 0.84, 8);
    assert_ne!(
        hit_a1, hit_b1,
        "Distinct `seed` values with analog_drift > 0 must produce distinct deterministic hits"
    );
    dm_seed_a.reset_impl();
    let hit_a1_reset = render_single_pad_hit(&mut dm_seed_a, &mut pool, NOTE_CLOSED_HAT_1, 0.84, 8);
    assert_eq!(
        hit_a1, hit_a1_reset,
        "`reset_impl` must deterministically reproduce the exact `seed`-driven hit"
    );

    // 3. 100 hits across all 8 voices with pseudo-random velocities: 0 NaN/Inf, 0 denormals, 0 onset clicks
    for &note in &VOICES_TO_STRESS {
        let mut dm = DrumMachineNode::new();
        dm.activate_impl(f64::from(SR_48K), BLOCK_256);
        dm.set_parameter_impl("analog_drift", DataValue::Control(0.35));
        dm.set_parameter_impl("seed", DataValue::Control(150.0));
        dm.set_parameter_impl("drive", DataValue::Control(0.24));

        let mut rng = 0x1234_5678_u32 ^ u32::from(note);
        let mut prev_l = 0.0_f32;
        let mut max_step = 0.0_f32;
        let mut frames_until_hit = 0_usize;
        let mut hits_fired = 0_usize;

        while hits_fired < RANDOM_HITS {
            if frames_until_hit < BLOCK_256 {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                let vel = 0.15 + 0.85 * ((rng & 0xFFFF) as f32 / 65_535.0);
                dm.handle_midi_event_impl(TimedMidiEvent {
                    timing: frames_until_hit as u32,
                    event: MidiEvent::NoteOn {
                        channel: 9,
                        note,
                        velocity: vel,
                    },
                });
                frames_until_hit += HIT_STRIDE_FRAMES;
                hits_fired += 1;
            }
            frames_until_hit = frames_until_hit.saturating_sub(BLOCK_256);
            let out = dm.process_buffer(pool.get_data_batch(1), BLOCK_256, &mut pool, &ctx);
            let raw = out[0].as_audio().expect("audio").as_raw();
            for &s in raw {
                assert!(s.is_finite(), "Note {note} produced non-finite sample {s}");
                assert!(
                    s == 0.0 || s.abs() >= DENORMAL_FLOOR,
                    "Note {note} leaked subnormal/denormal sample {s:e}"
                );
            }
            for f in 0..BLOCK_256 {
                let l = raw[f * STEREO_CH];
                max_step = max_step.max((l - prev_l).abs());
                prev_l = l;
            }
            out.return_to_pool(&mut pool);
        }
        assert!(
            max_step < 1.25,
            "Note {note} across 100 random-velocity hits produced onset click step {max_step:.4}"
        );
    }

    // 4. Gate R: driven high-snap kicks (`snap = 0.90`, `drive = 0.24`) must emit zero
    //    isolated >6 kHz 4th-order Butterworth one-sample clicks (no `soft_clip` f'' knee).
    assert_zero_driven_kick_hf_clicks(&mut pool, &ctx);

    crate::buffer_pool::set_allow_pool_expansion(false);
}

fn assert_zero_driven_kick_hf_clicks(pool: &mut AudioBufferPool, ctx: &ProcessContext) {
    const TOTAL_SECONDS: usize = 4;
    const TOTAL_FRAMES: usize = (SR_48K as usize) * TOTAL_SECONDS;
    const TOTAL_BLOCKS: usize = TOTAL_FRAMES / BLOCK_256;
    const CLICK_HPF_HZ: f64 = 6_000.0;
    const CLICK_WINDOW_FRAMES: usize = 960;
    const CLICK_ABS_FLOOR: f64 = 0.02;
    const CLICK_ISOLATION_RATIO: f64 = 3.0;
    const CLICK_LOCAL_RATIO: f64 = 9.0;
    const CLICK_NEIGHBOUR: usize = 2;
    const SIXTEENTH_FRAMES: usize = 4_800;

    let mut dm = DrumMachineNode::new();
    dm.activate_impl(f64::from(SR_48K), BLOCK_256);
    dm.set_parameter_impl("pad0_pitch", DataValue::Control(0.34));
    dm.set_parameter_impl("pad0_decay", DataValue::Control(0.26));
    dm.set_parameter_impl("pad0_tone", DataValue::Control(0.62));
    dm.set_parameter_impl("pad0_snap", DataValue::Control(0.90));
    dm.set_parameter_impl("pad0_comp", DataValue::Control(0.24));

    let pattern_vels: [(usize, f32); 6] = [
        (0, 1.0),
        (4, 0.94),
        (6, 0.82),
        (8, 0.98),
        (12, 0.94),
        (14, 0.86),
    ];
    let mut mono = Vec::with_capacity(TOTAL_FRAMES);
    for blk in 0..TOTAL_BLOCKS {
        let blk_start = blk * BLOCK_256;
        let blk_end = blk_start + BLOCK_256;
        for step in 0..(TOTAL_FRAMES / SIXTEENTH_FRAMES) {
            let hit_frame = step * SIXTEENTH_FRAMES;
            if (blk_start..blk_end).contains(&hit_frame)
                && let Some(&(_, vel)) = pattern_vels.iter().find(|&&(s, _)| s == (step & 15))
            {
                dm.handle_midi_event_impl(TimedMidiEvent {
                    timing: (hit_frame - blk_start) as u32,
                    event: MidiEvent::NoteOn {
                        channel: 9,
                        note: 36,
                        velocity: vel,
                    },
                });
            }
        }
        let out = dm.process_buffer(pool.get_data_batch(1), BLOCK_256, pool, ctx);
        let raw = out[0].as_audio().expect("audio").as_raw();
        for f in 0..BLOCK_256 {
            mono.push(f64::from(raw[f * STEREO_CH]));
        }
        out.return_to_pool(pool);
    }

    let wc = (core::f64::consts::PI * CLICK_HPF_HZ / f64::from(SR_48K)).tan();
    let wc2 = wc * wc;
    for k in 0..2_usize {
        let theta = core::f64::consts::PI * ((2 * k + 1) as f64) / 8.0;
        let alpha = 2.0 * theta.sin();
        let a0 = 1.0 + alpha * wc + wc2;
        let (b0, b1, b2) = (1.0 / a0, -2.0 / a0, 1.0 / a0);
        let (a1, a2) = (2.0 * (wc2 - 1.0) / a0, (1.0 - alpha * wc + wc2) / a0);
        let (mut z1, mut z2) = (0.0_f64, 0.0_f64);
        for s in &mut mono {
            let x = *s;
            let y = b0 * x + z1;
            z1 = b1 * x - a1 * y + z2;
            z2 = b2 * x - a2 * y;
            *s = y;
        }
    }
    let deriv: Vec<f64> = mono.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
    let half_w = (CLICK_WINDOW_FRAMES - 1) / 2;
    let mut clicks = 0_usize;
    let mut last: isize = -(CLICK_WINDOW_FRAMES as isize);
    for i in CLICK_WINDOW_FRAMES..(deriv.len() - CLICK_WINDOW_FRAMES) {
        let d = deriv[i];
        if d <= CLICK_ABS_FLOOR
            || d <= CLICK_ISOLATION_RATIO
                * deriv[i - CLICK_NEIGHBOUR].max(deriv[i + CLICK_NEIGHBOUR])
        {
            continue;
        }
        let start = (i + half_w).saturating_sub(CLICK_WINDOW_FRAMES - 1);
        let end = (i + half_w + 1).min(deriv.len());
        let rms = (deriv[start..end].iter().map(|v| v * v).sum::<f64>()
            / (CLICK_WINDOW_FRAMES as f64))
            .sqrt();
        if d > CLICK_LOCAL_RATIO * rms && (i as isize) - last > (CLICK_WINDOW_FRAMES as isize) {
            clicks += 1;
            last = i as isize;
        }
    }
    assert_eq!(
        clicks, 0,
        "Driven KickSynth produced {clicks} isolated >6 kHz clicks over {TOTAL_SECONDS}s"
    );
}

#[test]
fn test_ml88_subblock_slice_invariance_and_default_snare_wire_transient() {
    const TOTAL_FRAMES: usize = 32_768;
    const SUB_BLOCK: usize = 32;
    const SECOND_HIT_FRAME: usize = 24_000;

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);

    let dm_def = DrumMachineNode::new();
    assert!(
        (dm_def.pad_bank.pad_snaps[PAD_IDX_SNARE] - 0.22).abs() < 1.0e-6,
        "Default DrumMachineNode snare pad must enable snare strainer wires (0.22)"
    );

    let render_with_block = |blk: usize, pool: &mut AudioBufferPool| -> Vec<f32> {
        let mut dm = DrumMachineNode::new();
        dm.activate_impl(f64::from(SR_48K), BLOCK_256);
        let mut out = Vec::with_capacity(TOTAL_FRAMES * STEREO_CH);
        let mut pos = 0_usize;
        while pos < TOTAL_FRAMES {
            for &hit in &[0_usize, SECOND_HIT_FRAME] {
                if hit >= pos && hit < pos + blk {
                    let t = (hit - pos) as u32;
                    for &note in &[NOTE_KICK, NOTE_CLOSED_HAT_1] {
                        dm.handle_midi_event_impl(TimedMidiEvent {
                            timing: t,
                            event: MidiEvent::NoteOn {
                                channel: 0,
                                note,
                                velocity: 0.9,
                            },
                        });
                    }
                }
            }
            let batch = dm.process_buffer(pool.get_data_batch(1), blk, pool, &ctx);
            if let Some(DataValue::Audio(b)) = batch.get(0) {
                out.extend_from_slice(b.as_raw());
            }
            batch.return_to_pool(pool);
            pos += blk;
        }
        out
    };

    let pcm_256 = render_with_block(BLOCK_256, &mut pool);
    let pcm_32 = render_with_block(SUB_BLOCK, &mut pool);
    let max_diff = pcm_256
        .iter()
        .zip(&pcm_32)
        .fold(0.0_f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(
        max_diff < 1.0e-6,
        "DrumMachineNode must be block-size invariant across choked fadeouts: max_diff={max_diff:.8}"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}
