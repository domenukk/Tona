//! CHALLENGER M1 — independent empirical verification of F3 (`MasterBus` in-graph
//! loudness + true-peak safety) and the shared 2-stage BS.1770 K-weighting.
//!
//! Renders known signals through `MasterBusNode::default()` at 44.1 kHz and
//! 48 kHz, then measures integrated LUFS + oversampled true-peak with the
//! offline `AudioAnalyzer`. Also stress-tests the limiter with a HOT input and
//! directly probes the shared `KWeightingFilter` (RLB high-pass + SR dependence)
//! and analysis/metering DRY consistency.
//!
//! Requires `--features all_modules` (`MasterBus` is gated).

use audio_engine::{
    dsp::k_weighting::{KWeightingFilter, k_weighting_coeffs},
    graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext},
    modules::{master_bus::MasterBusNode, metering::LufsMeterNode},
};
use tonalang::analysis::AudioAnalyzer;

/// Renders `seconds` of a two-tone stereo signal (100 Hz + 1 kHz, each scaled by
/// `amp`) through `node` and returns the captured (left, right) output samples.
fn render_master(
    node: &mut MasterBusNode,
    sample_rate: f32,
    seconds: f32,
    amp: f32,
) -> (Vec<f32>, Vec<f32>) {
    let channels = 2usize;
    let block = 128usize;
    let total = (sample_rate * seconds) as usize;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels,
        sample_rate: f64::from(sample_rate),
        ..Default::default()
    };
    let dp1 = core::f32::consts::TAU * 1000.0 / sample_rate;
    let dp2 = core::f32::consts::TAU * 100.0 / sample_rate;
    let mut ph1 = 0.0f32;
    let mut ph2 = 0.0f32;
    let mut left = Vec::with_capacity(total);
    let mut right = Vec::with_capacity(total);
    let mut done = 0usize;
    while done < total {
        let frames = block.min(total - done);
        let mut audio_in = pool.get_audio_buffer(frames, channels);
        {
            let raw = audio_in.as_raw_mut();
            for i in 0..frames {
                let s = amp * ((ph1).sin() + (ph2).sin());
                ph1 += dp1;
                ph2 += dp2;
                raw[i * channels] = s;
                raw[i * channels + 1] = s;
            }
        }
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(audio_in));
        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        if let Some(a) = out[0].as_audio() {
            let raw = a.as_raw();
            for i in 0..frames {
                left.push(raw[i * channels]);
                right.push(raw[i * channels + 1]);
            }
        }
        done += frames;
    }
    (left, right)
}

fn analyze(
    sample_rate: f32,
    left: &[f32],
    right: &[f32],
) -> tonalang::analysis::AudioAnalysisReport {
    AudioAnalyzer::new(sample_rate).analyze(left, right, 120.0)
}

#[test]
fn f3_masterbus_peak_safe_and_loud_44k() {
    let mut node = MasterBusNode::default();
    let (l, r) = render_master(&mut node, 44_100.0, 2.0, 0.4);
    let rep = analyze(44_100.0, &l, &r);
    eprintln!(
        "[F3 44.1k] LUFS={:.2} truePeakL={:.2} truePeakR={:.2} clip={}",
        rep.integrated_lufs, rep.true_peak_db_l, rep.true_peak_db_r, rep.clipping_samples_count
    );
    let tp = rep.true_peak_db_l.max(rep.true_peak_db_r);
    // Peak-safe requirement: true-peak must not exceed the -1 dBTP ceiling.
    // Allow a small tolerance for the sinc estimator; report the raw number.
    assert!(
        tp <= -1.0 + 0.3,
        "true-peak {tp:.3} dBTP exceeds -1 dBTP ceiling"
    );
    assert_eq!(
        rep.clipping_samples_count, 0,
        "no digital clipping expected"
    );
    assert!(rep.integrated_lufs.is_finite());
    assert!(
        (-13.0..0.0).contains(&rep.integrated_lufs),
        "LUFS {} not loud",
        rep.integrated_lufs
    );
}

#[test]
fn f3_masterbus_peak_safe_and_loud_48k() {
    let mut node = MasterBusNode::default();
    let (l, r) = render_master(&mut node, 48_000.0, 2.0, 0.4);
    let rep = analyze(48_000.0, &l, &r);
    eprintln!(
        "[F3 48k] LUFS={:.2} truePeakL={:.2} truePeakR={:.2} clip={}",
        rep.integrated_lufs, rep.true_peak_db_l, rep.true_peak_db_r, rep.clipping_samples_count
    );
    let tp = rep.true_peak_db_l.max(rep.true_peak_db_r);
    assert!(
        tp <= -1.0 + 0.3,
        "true-peak {tp:.3} dBTP exceeds -1 dBTP ceiling"
    );
    assert_eq!(
        rep.clipping_samples_count, 0,
        "no digital clipping expected"
    );
    assert!(
        (-13.0..0.0).contains(&rep.integrated_lufs),
        "LUFS {} not loud",
        rep.integrated_lufs
    );
}

#[test]
fn f3_limiter_tames_hot_input_no_intersample_overs() {
    // Drive the chain extremely hot (amp 4.0 => raw two-tone peaks ~8.0).
    let mut node = MasterBusNode::default();
    let (l, r) = render_master(&mut node, 44_100.0, 2.0, 4.0);
    let rep = analyze(44_100.0, &l, &r);
    let tp = rep.true_peak_db_l.max(rep.true_peak_db_r);
    eprintln!(
        "[F3 HOT] LUFS={:.2} truePeak={:.2} clip={}",
        rep.integrated_lufs, tp, rep.clipping_samples_count
    );
    // Even with a massively hot input, the oversampled limiter must keep the
    // output near/under the -1 dBTP ceiling and produce zero clipping.
    assert_eq!(rep.clipping_samples_count, 0, "hot input must not clip");
    assert!(
        tp <= -1.0 + 0.5,
        "hot-input true-peak {tp:.3} dBTP not contained by limiter"
    );
}

#[test]
fn kw_rlb_stage_attenuates_low_frequency() {
    // The full 2-stage K-weighting (incl. RLB high-pass) must attenuate a low
    // (50 Hz) tone far more than a mid (1 kHz) tone.
    let sr = 48_000.0f32;
    let rms_at = |freq: f32| -> f32 {
        let mut f = KWeightingFilter::new(sr);
        let dp = core::f32::consts::TAU * freq / sr;
        let mut ph = 0.0f32;
        let mut sum_sq = 0.0f64;
        let n = 48_000usize;
        for _ in 0..n {
            let y = f.process((ph).sin());
            ph += dp;
            sum_sq += f64::from(y * y);
        }
        (sum_sq / n as f64).sqrt() as f32
    };
    let vlow = rms_at(20.0); // below the ~38 Hz RLB corner -> strongly attenuated
    let low = rms_at(50.0);
    let mid = rms_at(1000.0);
    eprintln!(
        "[KW] rms(20Hz)={vlow:.5} rms(50Hz)={low:.5} rms(1kHz)={mid:.5} 50/1k={:.4} 20/1k={:.4}",
        low / mid,
        vlow / mid
    );
    // Monotone low-frequency attenuation: lower frequency -> more attenuation.
    assert!(vlow < low, "20 Hz must be attenuated more than 50 Hz");
    assert!(low < mid, "50 Hz must be attenuated relative to 1 kHz");
    // 20 Hz sits below the RLB high-pass corner and must be strongly removed.
    assert!(
        vlow < mid * 0.35,
        "sub-corner 20 Hz should be strongly attenuated (vlow={vlow}, mid={mid})"
    );
}

#[test]
fn kw_second_stage_removes_extra_low_end_vs_single_stage() {
    // Empirically prove the 2-stage filter differs from a single-stage (stage-1
    // shelf only) filter: for a low tone, adding the RLB stage removes MORE
    // energy, i.e. yields a lower RMS -> a different (more correct) LUFS.
    let sr = 48_000.0f32;
    let (s1, _s2) = k_weighting_coeffs(sr);
    let freq = 60.0f32;
    let dp = core::f32::consts::TAU * freq / sr;
    let n = 48_000usize;

    // Two-stage (shared filter).
    let mut two = KWeightingFilter::new(sr);
    // Single-stage: manual biquad using only stage-1 coeffs.
    let (mut x1, mut x2, mut y1, mut y2) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut ph = 0.0f32;
    let (mut sum_two, mut sum_one) = (0.0f64, 0.0f64);
    for _ in 0..n {
        let x = (ph).sin();
        ph += dp;
        let yt = two.process(x);
        sum_two += f64::from(yt * yt);
        let yo = s1.b0 * x + s1.b1 * x1 + s1.b2 * x2 - s1.a1 * y1 - s1.a2 * y2;
        x2 = x1;
        x1 = x;
        y2 = y1;
        y1 = yo;
        sum_one += f64::from(yo * yo);
    }
    let rms_two = (sum_two / n as f64).sqrt();
    let rms_one = (sum_one / n as f64).sqrt();
    eprintln!("[KW 60Hz] rms_single_stage={rms_one:.5} rms_two_stage={rms_two:.5}");
    assert!(
        rms_two < rms_one * 0.9,
        "2-stage must remove more low-end than single-stage"
    );
}

#[test]
fn kw_coeffs_change_with_sample_rate() {
    let (s1_48, s2_48) = k_weighting_coeffs(48_000.0);
    let (s1_44, s2_44) = k_weighting_coeffs(44_100.0);
    assert!(
        (s1_48.a1 - s1_44.a1).abs() > 1e-3,
        "stage1 a1 should change with SR"
    );
    assert!(
        (s2_48.a1 - s2_44.a1).abs() > 1e-4,
        "stage2 a1 should change with SR"
    );
}

#[test]
fn kw_analysis_and_metering_agree_for_steady_signal() {
    // DRY consistency: the offline AudioAnalyzer (analysis.rs) and the in-graph
    // LufsMeterNode (metering.rs) share the K-weighting filter, so for a STEADY
    // signal (where BS.1770 gating and simple mean converge) they must report
    // close integrated LUFS at the same sample rate.
    let sr = 48_000.0f32;
    let seconds = 4.0f32;
    let n = (sr * seconds) as usize;
    let freq = 1000.0f32;
    let amp = 0.5f32;
    let dp = core::f32::consts::TAU * freq / sr;

    // Build a steady stereo signal.
    let mut left = Vec::with_capacity(n);
    let mut right = Vec::with_capacity(n);
    let mut ph = 0.0f32;
    for _ in 0..n {
        let s = amp * (ph).sin();
        ph += dp;
        left.push(s);
        right.push(s);
    }

    // Offline path.
    let rep = AudioAnalyzer::new(sr).analyze(&left, &right, 120.0);
    let offline = rep.integrated_lufs;

    // In-graph path: feed the same signal through a standalone LufsMeterNode.
    let channels = 2usize;
    let block = 128usize;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels,
        sample_rate: f64::from(sr),
        ..Default::default()
    };
    let mut meter = LufsMeterNode::new();
    let mut done = 0usize;
    while done < n {
        let frames = block.min(n - done);
        let mut audio_in = pool.get_audio_buffer(frames, channels);
        {
            let raw = audio_in.as_raw_mut();
            for i in 0..frames {
                raw[i * channels] = left[done + i];
                raw[i * channels + 1] = right[done + i];
            }
        }
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(audio_in));
        drop(meter.process_buffer(batch, frames, &mut pool, &ctx));
        done += frames;
    }
    let ingraph = meter.integrated_lufs;
    eprintln!(
        "[DRY] offline_lufs={offline:.3} ingraph_lufs={ingraph:.3} diff={:.3}",
        (offline - ingraph).abs()
    );
    assert!(offline.is_finite() && ingraph.is_finite());
    assert!(
        (offline - ingraph).abs() < 1.5,
        "analysis.rs ({offline}) and metering.rs ({ingraph}) LUFS should agree for a steady signal"
    );
}
