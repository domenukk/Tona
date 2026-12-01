use tonband::{dsp::dj_filter::DjFilter, graph::GraphNode, modules::dj_filter::DjFilterNode};

use crate::harness::TestHarness;

const SR: f32 = 44_100.0;

/// Single-bin (Goertzel-style) magnitude of `signal` at `freq`.
fn bin_magnitude(signal: &[f32], freq: f32) -> f32 {
    let mut re = 0.0f32;
    let mut im = 0.0f32;
    for (i, &s) in signal.iter().enumerate() {
        let angle = -std::f32::consts::TAU * freq * (i as f32) / SR;
        re += s * angle.cos();
        im += s * angle.sin();
    }
    re.hypot(im)
}

/// Run a two-tone (200 Hz + 8 kHz) broadband signal through the DJ filter at a
/// given `color` and return the resulting spectral centroid across those tones.
fn dj_filter_centroid(color: f32) -> f32 {
    let low = 200.0;
    let high = 8000.0;
    let mut filter = DjFilter::new();
    filter.set_params(color, SR);

    let total = 8192;
    let warmup = 2048;
    let mut out = Vec::with_capacity(total - warmup);
    for i in 0..total {
        let t = i as f32 / SR;
        let x = 0.5 * (std::f32::consts::TAU * low * t).sin()
            + 0.5 * (std::f32::consts::TAU * high * t).sin();
        let y = filter.process(x, color);
        if i >= warmup {
            out.push(y);
        }
    }

    let m_low = bin_magnitude(&out, low);
    let m_high = bin_magnitude(&out, high);
    (low * m_low + high * m_high) / (m_low + m_high)
}

/// Sweeping the macro knob from low-pass (color < 0.5) to high-pass
/// (color > 0.5) must move the spectral centroid upward: the LP setting keeps
/// the low tone and drops the high tone, the HP setting does the opposite.
#[test]
fn test_dj_filter_lp_to_hp_sweep_moves_centroid_up() {
    // color 0.25 -> LP, cutoff ~632 Hz; color 0.75 -> HP, cutoff ~632 Hz.
    let centroid_lp = dj_filter_centroid(0.25);
    let centroid_hp = dj_filter_centroid(0.75);

    assert!(
        centroid_lp < 1500.0,
        "Low-pass centroid should sit near the low tone, got {centroid_lp} Hz"
    );
    assert!(
        centroid_hp > 4000.0,
        "High-pass centroid should sit near the high tone, got {centroid_hp} Hz"
    );
    assert!(
        centroid_hp > centroid_lp,
        "Sweeping LP->HP must raise the centroid: lp={centroid_lp} hp={centroid_hp}"
    );
}

/// Low-pass cutoff for a given `color < 0.5`, matching `DjFilter::set_params`.
fn lp_cutoff(color: f32) -> f32 {
    let amt = color / 0.5;
    20.0 * 1000.0f32.powf(amt)
}

/// Steady-state gain (output RMS / input RMS) of a sine at the filter's own
/// cutoff frequency for a given low-pass `color`.
fn gain_at_cutoff(color: f32) -> f32 {
    let cutoff = lp_cutoff(color);
    let mut filter = DjFilter::new();
    filter.set_params(color, SR);

    let total = 8192;
    let warmup = 4096;
    let mut in_sq = 0.0f64;
    let mut out_sq = 0.0f64;
    for i in 0..total {
        let t = i as f32 / SR;
        let x = (std::f32::consts::TAU * cutoff * t).sin();
        let y = filter.process(x, color);
        if i >= warmup {
            in_sq += f64::from(x) * f64::from(x);
            out_sq += f64::from(y) * f64::from(y);
        }
    }
    (out_sq / in_sq).sqrt() as f32
}

/// Resonance is specified to increase toward the 0.5 crossover. Objectively,
/// the resonant emphasis (gain at the filter's own cutoff) for a color near
/// the centre must exceed that of a color near the extreme.
#[test]
fn test_dj_filter_resonance_increases_toward_center() {
    let gain_near_center = gain_at_cutoff(0.4); // high resonance
    let gain_near_extreme = gain_at_cutoff(0.1); // low resonance

    assert!(
        gain_near_center > gain_near_extreme,
        "Resonant emphasis should be stronger near the crossover: center={gain_near_center} extreme={gain_near_extreme}"
    );
    // Near-centre resonance should actually boost the cutoff (peak gain > 1).
    assert!(
        gain_near_center > 1.0,
        "High-resonance setting should boost its cutoff, gain={gain_near_center}"
    );
}

#[test]
fn test_dj_filter_dsp_fidelity() {
    let mut filter = DjFilter::new();
    let sample_rate = 44_100.0;

    // Test bypass behavior
    filter.set_params(0.5, sample_rate);
    // At exactly 0.5, process should return the input identically
    let out = filter.process(1.0, 0.5);
    assert_eq!(out, 1.0, "Filter should bypass cleanly at 0.5 color");

    // Test that DC input into lowpass doesn't blow up
    filter.set_params(0.0, sample_rate);
    let mut out = 0.0;
    for _ in 0..100 {
        out = filter.process(1.0, 0.0);
    }
    assert!(!out.is_nan(), "Filter output should not be NaN");

    // Test high pass with DC
    filter.set_params(1.0, sample_rate);
    let mut out_hp = 0.0;
    for _ in 0..100 {
        out_hp = filter.process(1.0, 1.0);
    }
    assert!(!out_hp.is_nan(), "Filter output should not be NaN");
}

#[test]
fn test_dj_filter_node_integration() {
    let mut harness = TestHarness::new();
    let mut node = DjFilterNode::default();

    // Set filter_color to bypass
    node.set_parameter("filter_color", harness.create_control(0.5));

    let frames = 64;
    let input_data = vec![0.5; frames * 2]; // 2 channels
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    for val in out_data {
        // Since we provided DC of 0.5 and filter is in bypass, it should be 0.5 out.
        assert_eq!(val, 0.5, "Node bypass should pass audio identically");
    }

    // Set filter_color to lowpass to ensure processing path runs without error
    node.set_parameter("filter_color", harness.create_control(0.0));
    let input_data2 = vec![0.5; frames * 2];
    let input_buf2 = harness.create_audio(&input_data2, 2);
    let outputs2 = harness.process(&mut node, vec![input_buf2], frames);

    let out_data2 = TestHarness::get_audio_data(&outputs2[0]);
    assert!(!out_data2[0].is_nan(), "Node output should not be NaN");
}
