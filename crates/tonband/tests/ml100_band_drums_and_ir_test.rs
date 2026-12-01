//! Gate R & regression suite (`ML.100`) for Tier C.2 studio acoustic drums and impulse responses:
//! - `SnareSynth` inharmonic circular-membrane Bessel overtone `(1,1) = 1.593 * f0` + rim crack +
//!   sample-rate-invariant wire-noise PSD across `44.1 / 48 / 96 kHz`
//! - `CrashSynth` & `RideSynth` zero-DC strike transient (no `amp^3` DC bias) + distinct ride bell
//! - `size_of::<DrumMachineNode>() <= 1,024` bytes real-time cache invariant
//! - Original permissive `assets/audio/{guitar_cab_4x12_ir,studio_drum_room_ir}.wav` physical
//!   transfer-function & room-decay invariants wired through `ConvolutionNode`.

use std::path::PathBuf;

use tonband::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    dsp::drums::{CrashSynth, RideSynth, SnareSynth},
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    io::AudioFileReader,
    modules::{convolution::ConvolutionNode, drum_machine::DrumMachineNode},
};

const SR_44K: f32 = 44_100.0;
const SR_48K: f32 = 48_000.0;
const SR_96K: f32 = 96_000.0;
const MAX_DRUM_MACHINE_NODE_BYTES: usize = 1_024;
const BESSEL_J11_RATIO: f32 = 1.593_34;
const BESSEL_J21_RATIO: f32 = 2.135_55;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn dft_power(samples: &[f32], freq_hz: f32, sr: f32) -> f64 {
    let n = samples.len().max(1) as f64;
    let (re, im) = samples
        .iter()
        .enumerate()
        .fold((0.0_f64, 0.0_f64), |(re, im), (i, &x)| {
            let hann = 0.5 * (1.0 - (core::f64::consts::TAU * (i as f64) / n).cos());
            let ph = core::f64::consts::TAU * f64::from(freq_hz) * (i as f64) / f64::from(sr);
            (
                re + f64::from(x) * hann * ph.cos(),
                im - f64::from(x) * hann * ph.sin(),
            )
        });
    (re * re + im * im) / (n * n)
}

fn band_rms_db(samples: &[f32], f_lo: f32, f_hi: f32, bins: usize, sr: f32) -> f64 {
    let mut sum = 0.0_f64;
    for k in 0..bins {
        let u = (k as f32) / ((bins.saturating_sub(1).max(1)) as f32);
        let f = f_lo + u * (f_hi - f_lo);
        sum += dft_power(samples, f, sr);
    }
    10.0 * (sum / (bins.max(1) as f64)).max(1.0e-20).log10()
}

#[test]
fn ml100_snare_circular_membrane_bessel_modes_and_sr_invariant_wire_psd() {
    // 1. Inharmonic Bessel (1,1) = 1.593*f0 and (2,1) = 2.136*f0 ring with wires muted (snap=0).
    let pitch = 0.48_f32;
    let f0_hz = 105.0 + pitch * 175.0; // 189.0 Hz studio J-pop snare tuning
    let mut snare = SnareSynth::new(SR_48K);
    snare.trigger();
    let total = (0.28 * SR_48K) as usize;
    let buf: Vec<f32> = (0..total)
        .map(|_| snare.process(pitch, 0.45, 1.0, 1.0, 0.0, 0.72))
        .collect();
    assert!(buf.iter().all(|s| s.is_finite() && s.abs() <= 1.0));

    // Measure post-pitch-drop ring tail (35..140 ms) so membrane modal frequencies are stationary.
    let tail = &buf[(0.035 * SR_48K) as usize..(0.140 * SR_48K) as usize];
    let p_j11 = 10.0
        * dft_power(tail, f0_hz * BESSEL_J11_RATIO, SR_48K)
            .max(1e-20)
            .log10();
    let p_j21 = 10.0
        * dft_power(tail, f0_hz * BESSEL_J21_RATIO, SR_48K)
            .max(1e-20)
            .log10();
    let p_between = 10.0 * dft_power(tail, f0_hz * 1.84, SR_48K).max(1e-20).log10();
    assert!(
        p_j11 >= p_between + 8.0 && p_j21 >= p_between + 5.0,
        "SnareSynth must exhibit distinct Bessel (1,1)=1.593*f0 ({p_j11:.1} dB) & (2,1)=2.136*f0 ({p_j21:.1} dB) membrane peaks above off-mode valley ({p_between:.1} dB)"
    );

    // 2. Wire-noise 2.5-7.5 kHz RMS consistency across 44.1 / 48 / 96 kHz (within 1.8 dB).
    let wire_band_at_sr = |sr: f32| -> f64 {
        let mut s = SnareSynth::new(sr);
        s.noise.set_seed(0x51A2_E096);
        s.trigger();
        let n = (0.18 * sr) as usize;
        let out: Vec<f32> = (0..n)
            .map(|_| s.process(0.42, 0.40, 1.0, 1.0, 0.92, 0.50))
            .collect();
        let win = &out[(0.020 * sr) as usize..(0.120 * sr) as usize];
        band_rms_db(win, 2_500.0, 7_500.0, 40, sr)
    };
    let db_44 = wire_band_at_sr(SR_44K);
    let db_48 = wire_band_at_sr(SR_48K);
    let db_96 = wire_band_at_sr(SR_96K);
    assert!(
        (db_96 - db_48).abs() <= 1.8 && (db_48 - db_44).abs() <= 1.5,
        "SnareSynth wire rattle PSD must stay sample-rate-invariant across 44.1/48/96 kHz: 44.1k={db_44:.2} dB, 48k={db_48:.2} dB, 96k={db_96:.2} dB"
    );
}

#[test]
fn ml100_crash_and_ride_zero_dc_attack_natural_shimmer_and_node_size_budget() {
    assert!(
        core::mem::size_of::<DrumMachineNode>() <= MAX_DRUM_MACHINE_NODE_BYTES,
        "DrumMachineNode size {} exceeded {} B cache budget",
        core::mem::size_of::<DrumMachineNode>(),
        MAX_DRUM_MACHINE_NODE_BYTES
    );

    let mut crash = CrashSynth::new(SR_48K);
    crash.noise.set_seed(0xC2A5_8001);
    crash.trigger();
    let c_buf: Vec<f32> = (0..(0.60 * SR_48K) as usize)
        .map(|_| crash.process_with_tone(0.52, 0.65, 1.0, 1.0, 0.55))
        .collect();

    let mut ride = RideSynth::new(SR_48K);
    ride.noise.set_seed(0x21DE_8002);
    ride.trigger();
    let r_buf: Vec<f32> = (0..(0.60 * SR_48K) as usize)
        .map(|_| ride.process_with_tone(0.52, 0.60, 1.0, 1.0, 0.55))
        .collect();

    // Attack window (first 12 ms) must be zero-DC (no unipolar `amp^3` bias on shimmer HPF path).
    let atk_n = (0.012 * SR_48K) as usize;
    let crash_dc = (c_buf[..atk_n].iter().sum::<f32>() / (atk_n as f32)).abs();
    let ride_dc = (r_buf[..atk_n].iter().sum::<f32>() / (atk_n as f32)).abs();
    assert!(
        crash_dc < 0.008 && ride_dc < 0.008,
        "Crash/Ride attack must stay zero-DC (< 0.008), got crash_dc={crash_dc:.5}, ride_dc={ride_dc:.5}"
    );

    // Acoustic air absorption: early splash (5..45 ms) has brighter HF/mid tilt than late tail (240..420 ms).
    let early = &c_buf[(0.005 * SR_48K) as usize..(0.045 * SR_48K) as usize];
    let late = &c_buf[(0.240 * SR_48K) as usize..(0.420 * SR_48K) as usize];
    let early_tilt = band_rms_db(early, 6_500.0, 12_000.0, 28, SR_48K)
        - band_rms_db(early, 1_200.0, 3_200.0, 20, SR_48K);
    let late_tilt = band_rms_db(late, 6_500.0, 12_000.0, 28, SR_48K)
        - band_rms_db(late, 1_200.0, 3_200.0, 20, SR_48K);
    assert!(
        early_tilt > late_tilt + 2.0,
        "CrashSynth HF sizzle must damp faster than bronze body: early_tilt={early_tilt:.1} dB vs late_tilt={late_tilt:.1} dB"
    );
}

#[test]
fn ml100_bundled_guitar_cab_and_studio_drum_room_irs_convolve_cleanly() {
    set_allow_pool_expansion(true);
    let root = repo_root();
    let cab_path = root.join("assets/audio/guitar_cab_4x12_ir.wav");
    let room_path = root.join("assets/audio/studio_drum_room_ir.wav");

    let cab_reader = AudioFileReader::open(cab_path.to_str().expect("utf8")).expect("open cab IR");
    assert_eq!(cab_reader.channels, 1);
    assert_eq!(cab_reader.sample_rate, 48_000);
    let cab_ir = cab_reader.read_samples();
    assert!((1_024..=8_192).contains(&cab_ir.len()));

    let room_reader =
        AudioFileReader::open(room_path.to_str().expect("utf8")).expect("open room IR");
    assert_eq!(room_reader.channels, 1);
    assert_eq!(room_reader.sample_rate, 48_000);
    let room_ir = room_reader.read_samples();
    assert!((8_192..=48_000).contains(&room_ir.len()));

    // Convolve unit impulse through guitar_cab_4x12_ir.wav via ConvolutionNode (wet = 1.0).
    let mut cab_node = ConvolutionNode::new_with_ir(&cab_ir);
    cab_node.mix = 1.0;
    cab_node.activate(f64::from(SR_48K), 512);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, 2, 10_000);
    let mut impulse_resp = Vec::with_capacity(4_096);
    for blk in 0..8_usize {
        let mut in_buf = pool.get_audio_buffer(512, 1);
        in_buf.as_raw_mut().fill(0.0);
        if blk == 0 {
            in_buf.as_raw_mut()[0] = 1.0;
        }
        let inputs = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Control(1.0)]);
        let out = cab_node.process_buffer(inputs, 512, &mut pool, &ctx);
        let audio = out[0].as_audio().expect("Convolution stereo output");
        for frame in audio.as_raw().chunks_exact(audio.channels.max(1)) {
            impulse_resp.push(frame[0]);
        }
        out.return_to_pool(&mut pool);
    }
    let presence_db = band_rms_db(&impulse_resp, 1_800.0, 3_200.0, 16, SR_48K);
    let fizz_db = band_rms_db(&impulse_resp, 8_500.0, 14_000.0, 16, SR_48K);
    let sub_db = band_rms_db(&impulse_resp, 30.0, 55.0, 8, SR_48K);
    assert!(
        presence_db - fizz_db >= 18.0 && presence_db - sub_db >= 12.0,
        "4x12 cabinet IR must project 1.8-3.2 kHz presence ({presence_db:.1} dB) while rolling off >8.5 kHz fizz ({fizz_db:.1} dB) and <55 Hz sub ({sub_db:.1} dB)"
    );

    // Room IR must decay smoothly by >= 18 dB from early field (10..80 ms) to late tail (260..360 ms).
    let e_early: f64 = room_ir[(0.010 * SR_48K) as usize..(0.080 * SR_48K) as usize]
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum::<f64>()
        / (0.070 * f64::from(SR_48K));
    let e_late: f64 = room_ir[(0.260 * SR_48K) as usize..(0.360 * SR_48K) as usize]
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum::<f64>()
        / (0.100 * f64::from(SR_48K));
    let decay_db = 10.0 * (e_early / e_late.max(1e-20)).log10();
    assert!(
        decay_db >= 18.0,
        "studio_drum_room_ir.wav must exhibit realistic >= 18 dB studio room decay, got {decay_db:.1} dB"
    );
}
