//! Comprehensive architecture, exact-math, A2-Lite/A2-Full SIMD-vs-scalar parity,
//! `SlimmableWaveNet`, `SlimmableContainer`, bundled `assets/models/*.nam`, and
//! zero-RT-allocation tests for `tonband::modules::neural_amp`.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    path::PathBuf,
};

use tonband::modules::neural_amp::{
    NamDspModel,
    a2_planar::{
        A2_DILATIONS, A2_FULL_CHANNELS, A2_HEAD_KERNEL_SIZE, A2_KERNEL_SIZES, A2_LITE_CHANNELS,
        A2_NUM_LAYERS, A2_PREWARM_SAMPLES, detect_a2_channels,
    },
    schema::NamDocumentJson,
    wavenet::{GenericWaveNet, SlimmableWaveNet},
};

struct CountingAlloc;

thread_local! {
    static TRACKING: Cell<bool> = const { Cell::new(false) };
    static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
    static DEALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Delegates directly to `std::alloc::System` while tracking per-thread RT allocations.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if matches!(TRACKING.try_with(Cell::get), Ok(true)) {
            ALLOC_COUNT.with(|c| c.set(c.get() + 1));
        }
        // SAFETY: Forwards exact layout to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if matches!(TRACKING.try_with(Cell::get), Ok(true)) {
            DEALLOC_COUNT.with(|c| c.set(c.get() + 1));
        }
        // SAFETY: Forwards exact pointer and layout to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: CountingAlloc = CountingAlloc;

fn assert_zero_rt_allocs<F: FnOnce()>(label: &str, f: F) {
    ALLOC_COUNT.with(|c| c.set(0));
    DEALLOC_COUNT.with(|c| c.set(0));
    TRACKING.with(|t| t.set(true));
    f();
    TRACKING.with(|t| t.set(false));
    let allocs = ALLOC_COUNT.with(Cell::get);
    let deallocs = DEALLOC_COUNT.with(Cell::get);
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "RT heap activity detected in {label}: allocs={allocs}, deallocs={deallocs}"
    );
}

fn exact_sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

fn deterministic_weight(idx: usize, scale: f32) -> f32 {
    // Low-amplitude deterministic pseudo-random weights in [-scale, +scale] that keep
    // deep 23-layer A2 activations well inside the linear/nonlinear operating range.
    let phase = (idx as f64) * 1.618_033_988_749_895 + 0.37;
    (phase.sin() as f32) * scale
}

fn build_a2_wavenet_json(channels: usize, weight_scale: f32) -> (String, usize) {
    let mut weights = Vec::new();
    // 1. rechannel (C)
    for ci in 0..channels {
        weights.push(if ci == 0 { 0.45 } else { -0.25 / (ci as f32) });
    }
    // 2. 23 A2 layers: conv (C*C*K), conv_bias (C), mixin (C), layer1x1 (C*C), layer1x1_bias (C)
    assert_eq!(A2_KERNEL_SIZES.len(), A2_NUM_LAYERS);
    for (li, &k_size) in A2_KERNEL_SIZES.iter().enumerate() {
        let conv_count = channels * channels * k_size;
        for j in 0..conv_count {
            weights.push(deterministic_weight(li * 1009 + j, weight_scale));
        }
        for j in 0..channels {
            weights.push(deterministic_weight(
                li * 2003 + j + 17,
                weight_scale * 0.25,
            ));
        }
        for j in 0..channels {
            weights.push(deterministic_weight(li * 3001 + j + 31, weight_scale * 0.8));
        }
        for r in 0..channels {
            for c in 0..channels {
                let diag = if r == c { 0.35 } else { 0.0 };
                weights.push(
                    diag + deterministic_weight(li * 4001 + r * channels + c + 53, weight_scale),
                );
            }
        }
        for j in 0..channels {
            weights.push(deterministic_weight(li * 5003 + j + 71, weight_scale * 0.2));
        }
    }
    // 3. head (C * 16), head_bias (1), head_scale (1)
    for j in 0..(channels * A2_HEAD_KERNEL_SIZE) {
        weights.push(deterministic_weight(90_001 + j, 0.08));
    }
    weights.push(0.015); // non-zero head_bias exercises exact 6,347-sample prewarm steady state
    weights.push(0.9); // head_scale

    let ks_json: String = A2_KERNEL_SIZES
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let dil_json: String = A2_DILATIONS
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let w_json: String = weights
        .iter()
        .map(|w| format!("{w:.7}"))
        .collect::<Vec<_>>()
        .join(", ");

    let json = format!(
        r#"{{
            "version": "0.7.0",
            "sample_rate": 48000,
            "architecture": "WaveNet",
            "config": {{
                "in_channels": 1,
                "head_scale": 1.0,
                "layers": [{{
                    "input_size": 1,
                    "condition_size": 1,
                    "channels": {channels},
                    "bottleneck": {channels},
                    "kernel_sizes": [{ks_json}],
                    "dilations": [{dil_json}],
                    "activation": "LeakyReLU",
                    "gating_mode": "none",
                    "layer1x1": {{ "active": true, "groups": 1 }},
                    "head1x1": {{ "active": false, "groups": 1 }},
                    "head": {{ "out_channels": 1, "kernel_size": {A2_HEAD_KERNEL_SIZE}, "bias": true }}
                }}]
            }},
            "weights": [{w_json}]
        }}"#
    );
    (json, weights.len())
}

fn test_stimulus(len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| {
            let t = i as f32;
            let impulse = if i == 0 || i == 137 { 0.6 } else { 0.0 };
            0.35 * (t * 0.13).sin() + 0.2 * (t * 0.37).cos() + impulse
        })
        .collect()
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

#[test]
fn lstm_single_and_two_layer_match_exact_gate_math_and_zero_rt_alloc() {
    // 1-layer, input_size=1, hidden_size=1 with non-zero h0 & c0 so initial state is verified.
    let w_ih_i = 0.8_f32;
    let w_hh_i = -0.3_f32;
    let w_ih_f = -0.4_f32;
    let w_hh_f = 0.5_f32;
    let w_ih_g = 1.2_f32;
    let w_hh_g = -0.6_f32;
    let w_ih_o = 0.5_f32;
    let w_hh_o = 0.4_f32;
    let b_i = 0.1_f32;
    let b_f = 0.2_f32;
    let b_g = -0.15_f32;
    let b_o = 0.05_f32;
    let h0 = 0.25_f32;
    let c0 = -0.35_f32;
    let head_w = 1.4_f32;
    let head_b = -0.05_f32;

    let json = format!(
        r#"{{
            "version": "0.7.0",
            "sample_rate": 48000,
            "architecture": "LSTM",
            "config": {{ "num_layers": 1, "input_size": 1, "hidden_size": 1 }},
            "weights": [
                {w_ih_i}, {w_hh_i},
                {w_ih_f}, {w_hh_f},
                {w_ih_g}, {w_hh_g},
                {w_ih_o}, {w_hh_o},
                {b_i}, {b_f}, {b_g}, {b_o},
                {h0},
                {c0},
                {head_w},
                {head_b}
            ]
        }}"#
    );

    let mut model = NamDspModel::from_json_str(&json, 16).expect("parse 1-layer LSTM");
    let input = [0.6_f32, -0.45_f32, 0.2_f32, 0.0_f32];
    let mut actual = [0.0_f32; 4];
    assert_zero_rt_allocs("LSTM 1-layer process_mono", || {
        model.process_mono(&input, &mut actual);
    });

    let mut h = h0;
    let mut c = c0;
    for (idx, &x) in input.iter().enumerate() {
        let i_g = exact_sigmoid(w_ih_i * x + w_hh_i * h + b_i);
        let f_g = exact_sigmoid(w_ih_f * x + w_hh_f * h + b_f);
        let g_g = (w_ih_g * x + w_hh_g * h + b_g).tanh();
        let o_g = exact_sigmoid(w_ih_o * x + w_hh_o * h + b_o);
        c = f_g * c + i_g * g_g;
        h = o_g * c.tanh();
        let expected = head_w * h + head_b;
        assert!(
            (actual[idx] - expected).abs() < 1.0e-6,
            "LSTM sample {idx}: got {}, expected {expected}",
            actual[idx]
        );
    }

    // Also verify 2-layer hidden_size=2 LSTM parses, produces finite non-silent output, and allocates 0.
    // Layer 0: cols=1+2=3, gates=8 -> w(24) + b(8) + h0(2) + c0(2) = 36
    // Layer 1: cols=2+2=4, gates=8 -> w(32) + b(8) + h0(2) + c0(2) = 44
    // Head: w(2) + b(1) = 3  => total 83 weights
    let weights_2l: Vec<f32> = (0..83).map(|i| deterministic_weight(i, 0.35)).collect();
    let w_str = weights_2l
        .iter()
        .map(|w| format!("{w:.6}"))
        .collect::<Vec<_>>()
        .join(", ");
    let json_2l = format!(
        r#"{{
            "version": "0.6.0",
            "sample_rate": 48000,
            "architecture": "LSTM",
            "config": {{ "num_layers": 2, "input_size": 1, "hidden_size": 2 }},
            "weights": [{w_str}]
        }}"#
    );
    let mut model_2l = NamDspModel::from_json_str(&json_2l, 64).expect("parse 2-layer LSTM");
    let stim = test_stimulus(64);
    let mut out_2l = vec![0.0_f32; 64];
    assert_zero_rt_allocs("LSTM 2-layer process_mono", || {
        model_2l.process_mono(&stim, &mut out_2l);
    });
    assert!(out_2l.iter().all(|s| s.is_finite()));
    assert!(out_2l.iter().any(|s| s.abs() > 1.0e-3));
}

fn verify_a2_simd_vs_scalar_parity(channels: usize, expected_weights: usize, weight_scale: f32) {
    assert_eq!(A2_PREWARM_SAMPLES, 6_347);
    let (json, count) = build_a2_wavenet_json(channels, weight_scale);
    assert_eq!(
        count, expected_weights,
        "A2 C={channels} exact weight count"
    );

    let doc = NamDocumentJson::parse_str(&json).expect("parse A2 document");
    let NamDocumentJson::WaveNet {
        config, weights, ..
    } = &doc
    else {
        panic!("expected WaveNet document");
    };
    assert_eq!(detect_a2_channels(config), Some(channels));

    // Process across irregular, non-SIMD-multiple block sizes (1, 7, 64, 131, 256) to stress
    // both vectorized 8-lane paths and scalar tail handling.
    let block_sizes = [1usize, 7, 64, 131, 256];
    let total_frames: usize = block_sizes.iter().sum();
    let stim = test_stimulus(total_frames);

    let max_block = *block_sizes.iter().max().expect("non-empty");
    let mut simd_model = NamDspModel::from_json_str(&json, max_block).expect("compile A2 SIMD");
    simd_model.prepare_and_prewarm(48_000.0, max_block);

    let mut scalar_model =
        GenericWaveNet::from_json(config, weights, 48_000.0, max_block).expect("compile A2 scalar");
    scalar_model.prepare_and_prewarm(48_000.0, max_block);

    let mut simd_out = vec![0.0_f32; total_frames];
    let mut scalar_out = vec![0.0_f32; total_frames];

    let mut cursor = 0usize;
    for &blk in &block_sizes {
        let inp = &stim[cursor..cursor + blk];
        let s_out = &mut simd_out[cursor..cursor + blk];
        let g_out = &mut scalar_out[cursor..cursor + blk];
        assert_zero_rt_allocs(&format!("A2 C={channels} SIMD blk={blk}"), || {
            simd_model.process_mono(inp, s_out);
        });
        scalar_model.process_planar(inp, blk, g_out, blk, blk);
        cursor += blk;
    }

    let mut max_diff = 0.0_f32;
    let mut peak = 0.0_f32;
    for (idx, (&a, &b)) in simd_out.iter().zip(&scalar_out).enumerate() {
        assert!(a.is_finite() && b.is_finite(), "non-finite at frame {idx}");
        max_diff = max_diff.max((a - b).abs());
        peak = peak.max(a.abs());
    }
    assert!(
        peak > 1.0e-3,
        "A2 C={channels} output unexpectedly silent: peak={peak}"
    );
    assert!(
        max_diff < 1.0e-5,
        "A2 C={channels} SIMD vs scalar mismatch: max_diff={max_diff}, peak={peak}"
    );
}

#[test]
fn wavenet_a2_lite_simd_matches_generic_scalar_and_zero_rt_alloc() {
    verify_a2_simd_vs_scalar_parity(A2_LITE_CHANNELS, 1_871, 0.06);
}

#[test]
fn wavenet_a2_full_simd_matches_generic_scalar_and_zero_rt_alloc() {
    verify_a2_simd_vs_scalar_parity(A2_FULL_CHANNELS, 12_146, 0.03);
}

#[test]
fn slimmable_wavenet_switches_channel_tiers_with_zero_rt_alloc() {
    // channels=4, bottleneck=4, kernel_size=1, dilations=[1], gating_mode="none", head1x1 inactive:
    // rechannel: 4*1 = 4
    // layer 0: conv(4*4*1=16) + conv_bias(4) + mixin(4*1=4) + layer1x1(4*4=16) + layer1x1_bias(4) = 44
    // head: 4*1 + bias(1) = 5
    // head_scale: 1  => total = 54 weights
    let mut weights = Vec::with_capacity(54);
    weights.extend([0.5_f32, 0.25, -0.35, 0.6]); // rechannel (channels 2..4 distinct from 0..2)
    for i in 0..16 {
        weights.push(if i % 5 == 0 { 0.4 } else { 0.05 });
    }
    weights.extend([0.0_f32; 4]); // conv_bias
    weights.extend([0.3_f32, -0.2, 0.45, -0.4]); // mixin
    for r in 0..4 {
        for c in 0..4 {
            weights.push(if r == c { 0.5 } else { 0.02 });
        }
    }
    weights.extend([0.0_f32; 4]); // layer1x1_bias
    weights.extend([0.35_f32, 0.25, 0.55, -0.45, 0.0]); // head + bias
    weights.push(1.0); // head_scale
    assert_eq!(weights.len(), 54);

    let w_json = weights
        .iter()
        .map(|w| format!("{w:.5}"))
        .collect::<Vec<_>>()
        .join(", ");
    let json = format!(
        r#"{{
            "version": "0.7.0",
            "sample_rate": 48000,
            "architecture": "WaveNet",
            "config": {{
                "head_scale": 1.0,
                "layers": [{{
                    "input_size": 1,
                    "condition_size": 1,
                    "channels": 4,
                    "bottleneck": 4,
                    "kernel_size": 1,
                    "dilations": [1],
                    "activation": "Tanh",
                    "gating_mode": "none",
                    "layer1x1": {{ "active": true, "groups": 1 }},
                    "head1x1": {{ "active": false, "groups": 1 }},
                    "head": {{ "out_channels": 1, "kernel_size": 1, "bias": true }},
                    "slimmable": {{
                        "method": "slice_channels_uniform",
                        "kwargs": {{ "allowed_channels": [2, 4] }}
                    }}
                }}]
            }},
            "weights": [{w_json}]
        }}"#
    );

    let doc = NamDocumentJson::parse_str(&json).expect("parse slimmable wavenet");
    let NamDocumentJson::WaveNet { config, .. } = &doc else {
        panic!("expected WaveNet");
    };
    assert!(SlimmableWaveNet::is_slimmable(config));

    let mut model = NamDspModel::from_json_str(&json, 64).expect("compile slimmable wavenet");
    model.prepare_and_prewarm(48_000.0, 64);
    let stim = test_stimulus(64);
    let mut out_lite = vec![0.0_f32; 64];
    let mut out_full = vec![0.0_f32; 64];

    assert_zero_rt_allocs("SlimmableWaveNet quality switch + process", || {
        model.set_slimmable_size(0.0);
        model.process_mono(&stim, &mut out_lite);
        model.set_slimmable_size(1.0);
        model.process_mono(&stim, &mut out_full);
    });

    assert!(out_lite.iter().all(|s| s.is_finite()));
    assert!(out_full.iter().all(|s| s.is_finite()));
    let max_delta = out_lite
        .iter()
        .zip(&out_full)
        .fold(0.0_f32, |acc, (&a, &b)| acc.max((a - b).abs()));
    assert!(
        max_delta > 1.0e-3,
        "expected distinct Lite (2-ch) vs Full (4-ch) SlimmableWaveNet outputs, max_delta={max_delta}"
    );
}

#[test]
fn slimmable_container_honors_strict_upper_tier_boundary_and_zero_rt_alloc() {
    // Tier 0 (max_value=0.5): gain 0.25; Tier 1 (max_value=1.0): gain 0.75.
    // Boundary rule: `val < submodels[i].max_value` => 0.49 picks Tier 0, 0.50 picks Tier 1.
    let json = r#"{
        "version": "0.7.0",
        "sample_rate": 48000,
        "architecture": "SlimmableContainer",
        "config": {
            "submodels": [
                {
                    "max_value": 0.5,
                    "model": {
                        "version": "0.7.0",
                        "sample_rate": 48000,
                        "architecture": "Linear",
                        "config": { "receptive_field": 1, "bias": false },
                        "weights": [0.25]
                    }
                },
                {
                    "max_value": 1.0,
                    "model": {
                        "version": "0.7.0",
                        "sample_rate": 48000,
                        "architecture": "Linear",
                        "config": { "receptive_field": 1, "bias": false },
                        "weights": [0.75]
                    }
                }
            ]
        },
        "weights": []
    }"#;

    let mut model = NamDspModel::from_json_str(json, 16).expect("parse SlimmableContainer");
    model.prepare_and_prewarm(48_000.0, 16);
    let input = [1.0_f32; 8];
    let mut out_below = [0.0_f32; 8];
    let mut out_at_boundary = [0.0_f32; 8];
    let mut out_top = [0.0_f32; 8];

    assert_zero_rt_allocs("SlimmableContainer boundary sweep", || {
        model.set_slimmable_size(0.49);
        model.process_mono(&input, &mut out_below);
        model.set_slimmable_size(0.50);
        model.process_mono(&input, &mut out_at_boundary);
        model.set_slimmable_size(1.0);
        model.process_mono(&input, &mut out_top);
    });

    assert!((out_below[7] - 0.25).abs() < 1.0e-6);
    assert!((out_at_boundary[7] - 0.75).abs() < 1.0e-6);
    assert!((out_top[7] - 0.75).abs() < 1.0e-6);
}

#[test]
fn bundled_assets_models_parse_render_cleanly_and_zero_rt_alloc() {
    let models_dir = repo_root().join("assets").join("models");
    let expected = [
        "studio_cab_lowpass.nam",
        "warm_tube_clean.nam",
        "smooth_overdrive_lstm.nam",
        "adaptive_crunch_slimmable.nam",
    ];
    let stim = test_stimulus(128);
    let dc_in = [1.0_f32; 64];

    for file_name in expected {
        let path = models_dir.join(file_name);
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("failed reading {}: {err}", path.display()));
        let mut model = NamDspModel::from_json_str(&text, 128)
            .unwrap_or_else(|err| panic!("failed compiling {file_name}: {err}"));
        model.prepare_and_prewarm(48_000.0, 128);

        let mut out = vec![0.0_f32; 128];
        assert_zero_rt_allocs(file_name, || {
            model.process_mono(&stim, &mut out);
        });
        assert!(
            out.iter().all(|s| s.is_finite()),
            "{file_name}: non-finite sample"
        );
        let peak = out.iter().fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(
            peak > 0.01 && peak < 4.0,
            "{file_name}: unexpected peak={peak}"
        );

        if file_name == "studio_cab_lowpass.nam" {
            let mut dc_out = [0.0_f32; 64];
            model.prepare_and_prewarm(48_000.0, 64);
            model.process_mono(&dc_in, &mut dc_out);
            assert!(
                (dc_out[63] - 1.0).abs() < 0.02,
                "studio_cab_lowpass.nam DC gain should be ~1.0, got {}",
                dc_out[63]
            );
        } else if file_name == "adaptive_crunch_slimmable.nam" {
            let mut lite = vec![0.0_f32; 128];
            let mut full = vec![0.0_f32; 128];
            model.set_slimmable_size(0.2);
            model.process_mono(&stim, &mut lite);
            model.set_slimmable_size(0.9);
            model.process_mono(&stim, &mut full);
            let diff = lite
                .iter()
                .zip(&full)
                .fold(0.0_f32, |a, (&x, &y)| a.max((x - y).abs()));
            assert!(
                diff > 1.0e-3,
                "adaptive_crunch_slimmable.nam tiers must differ"
            );
        }
    }
}
