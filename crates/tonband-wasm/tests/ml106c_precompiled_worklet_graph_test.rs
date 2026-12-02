//! Integration suite for `ML.106c`: off-real-time `.tona` graph compilation
//! (`compile_script_graph_json` / `try_compile_script_graph_json` / `compile_script_graph`) and
//! zero-compiler `AudioWorklet` installation (`WasmAudioRuntime::load_compiled_graph` /
//! `load_compiled_graph_quantized`).
//!
//! Verifies:
//! 1. Bit-exact stereo PCM (`f32::to_bits`), bit-exact 768-float binary telemetry, and exact
//!    `telemetry_manifest_json` + introspection parity against synchronous `load_script`.
//! 2. Click-free immediate live hot-swap (`quantize_bars = 0.0`) and bar-quantized hot-swap
//!    (`load_compiled_graph` auto-quantize + explicit `quantize_bars = 1.0`) with bit-exact parity.
//! 3. Strict rejection of malformed JSON, wrong `schema_version`, and invalid/non-finite BPM, loop,
//!    section, marker, event, and sample-buffer bounds while keeping playing audio 100% untouched.
//! 4. Duplicate non-empty `source` deduplication vs empty-source non-deduplication.
//! 5. Faster runtime installation than full `load_script` on a multi-track `stdlib` arrangement.

use std::{f32::consts::TAU, time::Instant};

use tonband_wasm::{
    BINARY_TELEMETRY_F32_LEN, PRECOMPILED_SCRIPT_SCHEMA_VERSION, PrecompiledScriptPayload,
    WasmAudioRuntime, WasmScriptLoadSummary, compile_script_graph, compile_script_graph_json,
    decode_precompiled_script_json, try_compile_script_graph_json, validate_precompiled_payload,
};

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const WORKLET_QUANTUM_FRAMES: usize = 128;
const PARITY_BLOCKS: usize = 96;
const TELEMETRY_STRIDE_BLOCKS: usize = 6;
const EXPECTED_TELEMETRY_LEN: usize = 768;
const MAX_HOT_SWAP_SAMPLE_JUMP: f32 = 0.35;
const MIN_AUDIBLE_RMS: f32 = 0.005;
const BENCH_ITERATIONS: usize = 7;

const PARITY_SONG_SOURCE: &str = r#"
use "stdlib/instruments/bass.tona"

bpm: 128
root: C3
scale: #minor

macro filter_open = 0.5 {
    lead.cutoff: 500hz..4.2khz
}

wobble = Lfo(rate: 1.5hz, shape: #sine)
sub = SubBass(voices: 2, cutoff: 160hz, gain: 0.65)
lead = PolySynth(waveform: #saw, cutoff: 1.5khz, res: 0.38, detune: 0.14, sustain: 0.8, gain: 0.9)
    .compressor(threshold: -14db, ratio: 3.5, attack: 8ms, release: 90ms)
    .chorus(rate: 0.8hz, depth: 0.5, mix: 0.35)
wobble -> lead.cutoff @ 0.25
kick = Drum(#kick, punch: 0.85)
snare = Drum(#snare, snap: 0.45)
hat = Drum(#hat_closed)
tex = Audio(warp: #off)
space = Reverb(mix: 1.0, decay: 0.6, damping: 0.4)
lead > space

mix {
    sub    -3.0db
    lead   -2.5db
    kick   -2.0db
    snare  -3.0db
    hat    -5.0db
    tex    -6.0db
    master -2.0db
}

#groove 2bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    sub   [C2 _ C2 _  Eb2 _ G2 _]@0.88
    lead  [C4 Eb4 G4 Bb4  G4 Eb4 C4 G3]@0.82
}

#lift 2bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ x _]
    hat   [x _ x _  x _ x _  x _ x _  x _ x _]
    sub   [F2 _ F2 _  G2 _ C2 _]@0.9
    lead  [F4 Ab4 C5 Eb5  D5 Bb4 G4 F4]@0.85
}

song {
    #groove 1
    #lift   3
    tex     1 "custom_hit.wav" dur: 1bars
    loop 1..5
}
"#;

const SWAP_SONG_A: &str = r#"
bpm: 120
root: C3
scale: #minor

pad = PolySynth(waveform: #saw, cutoff: 1.4khz, attack: 5ms, sustain: 0.9, release: 120ms, gain: 0.7)
kick = Drum(#kick, punch: 0.8)

#part_a 2bars {
    kick [X _ _ _  X _ _ _]
    pad  [C4 ~ ~ ~  Eb4 ~ ~ ~]@0.8
}
"#;

const SWAP_SONG_B: &str = r#"
bpm: 136
root: G3
scale: #minor

pad = PolySynth(waveform: #triangle, cutoff: 2.2khz, attack: 5ms, sustain: 0.85, release: 100ms, gain: 0.68)
kick = Drum(#kick, punch: 0.82)
hat = Drum(#hat_closed)

#part_b 2bars {
    kick [X _ _ _  X _ _ _]
    hat  [_ _ x _  _ _ x _]
    pad  [G4 Bb4 D5 C5  Bb4 G4 F4 D4]@0.78
}
"#;

const STDLIB_BENCH_SONG: &str = r#"
use "stdlib/instruments/bass.tona"
use "stdlib/instruments/keys.tona"
use "stdlib/instruments/leads.tona"
use "stdlib/instruments/pads.tona"
use "stdlib/instruments/plucks.tona"
use "stdlib/instruments/strings.tona"
use "stdlib/kits/genres.tona"

bpm: 126
root: D3
scale: #minor

sub = SubBass(voices: 2, cutoff: 145hz, gain: 0.65)
bass = PolySynth(waveform: #saw, cutoff: 780hz, res: 0.35, drive: 0.25, gain: 0.75)
    .compressor(threshold: -15db, ratio: 4.0)
lead = PolySynth(waveform: #saw, cutoff: 2.1khz, res: 0.32, detune: 0.18, gain: 0.8)
    .chorus(rate: 0.7hz, depth: 0.5, mix: 0.4)
    .reverb(0.2, decay: 0.55, damping: 0.45)
pad = PolySynth(waveform: #triangle, cutoff: 1.2khz, attack: 40ms, release: 240ms, gain: 0.6)
    .reverb(0.35, decay: 0.7, damping: 0.4)
arp = PolySynth(waveform: #square, cutoff: 1.8khz, decay: 120ms, sustain: 0.3, gain: 0.55)
kick = Drum(#kick, punch: 0.85)
snare = Drum(#snare, snap: 0.42)
hat = Drum(#hat_closed)

mix {
    sub    -3.0db
    bass   -3.5db
    lead   -3.0db
    pad    -5.0db
    arp    -5.5db
    kick   -2.5db
    snare  -3.0db
    hat    -5.5db
    master -2.5db
}

#intro 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    hat   [_ _ x _  _ _ x _  _ _ x _  _ _ x*2 _]
    sub   [D2 _ D2 _  F2 _ A2 _]@0.85
    pad   [D4 ~ F4 ~  A4 ~ C5 ~]@0.72
    arp   [D4 F4 A4 C5  D5 C5 A4 F4  G4 Bb4 D5 F5  E5 C5 A4 G4]@0.7
}

#drop 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x*2 _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ x]
    hat   [x _ x _  x _ x*2 _  x _ x _  x _ x*2 _]
    sub   [D2 _ D2 _  Bb1 _ C2 _]@0.92
    bass  [D3 D3 F3 G3  Bb2 Bb2 C3 A2]@0.84
    lead  [D5 C5 A4 G4  F4 G4 A4 C5  Bb4 A4 G4 F4  E4 F4 G4 A4]@0.82
    pad   [D4 ~ Bb3 ~  C4 ~ A3 ~]@0.75
    arp   [D4 A4 D5 F5  Bb3 F4 Bb4 D5  C4 G4 C5 E5  A3 E4 A4 C5]@0.74
}

song {
    #intro 1
    #drop  5
    loop 1..9
}
"#;

fn synth_test_sample(frames: usize, freq_hz: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let t = (i as f32) / SAMPLE_RATE_HZ;
            let env = (1.0 - (i as f32) / (frames as f32)).powi(2);
            (TAU * freq_hz * t).sin() * env * 0.6
        })
        .collect()
}

fn read_planar_output(rt: &WasmAudioRuntime, frames: usize) -> (Vec<f32>, Vec<f32>) {
    assert!(frames <= rt.max_planar_frames());
    // SAFETY: `planar_left_ptr` and `planar_right_ptr` point to `WasmAudioRuntime`'s pre-allocated
    // `MAX_WORKLET_PLANAR_FRAMES` `Vec<f32>` buffers, valid and initialized for `frames` elements.
    let left = unsafe { core::slice::from_raw_parts(rt.planar_left_ptr(), frames) }.to_vec();
    // SAFETY: Same pre-allocated right-channel planar slice invariant.
    let right = unsafe { core::slice::from_raw_parts(rt.planar_right_ptr(), frames) }.to_vec();
    (left, right)
}

fn read_binary_telemetry(rt: &mut WasmAudioRuntime) -> Vec<f32> {
    let len = rt.capture_telemetry_in_place();
    assert_eq!(len, EXPECTED_TELEMETRY_LEN);
    assert_eq!(len, BINARY_TELEMETRY_F32_LEN);
    assert_eq!(rt.telemetry_f32_len(), EXPECTED_TELEMETRY_LEN);
    // SAFETY: `telemetry_f32_ptr` points to `WasmAudioRuntime`'s fixed `telemetry_f32_buf` of
    // length `len == 768`, initialized in place by `capture_telemetry_in_place`.
    unsafe { core::slice::from_raw_parts(rt.telemetry_f32_ptr(), len) }.to_vec()
}

fn assert_f32_slices_bit_exact(actual: &[f32], expected: &[f32], context: &str) {
    assert_eq!(actual.len(), expected.len(), "{context}: length mismatch");
    for (idx, (&a, &e)) in actual.iter().zip(expected.iter()).enumerate() {
        assert!(
            a.is_finite() && e.is_finite(),
            "{context}[{idx}]: non-finite float actual={a}, expected={e}"
        );
        assert_eq!(
            a.to_bits(),
            e.to_bits(),
            "{context}[{idx}]: bit mismatch actual={a} ({:#010x}) vs expected={e} ({:#010x})",
            a.to_bits(),
            e.to_bits()
        );
    }
}

#[test]
fn test_ml106c_compile_script_graph_json_errors_and_bit_exact_pcm_and_telemetry_parity() {
    let broken_err = compile_script_graph_json(
        r#"bpm: 120
lead = ((( broken
"#,
    )
    .expect_err("must reject syntax");
    assert!(
        broken_err.starts_with("Tona compilation failed:"),
        "expected canonical prefix, got: {broken_err}"
    );
    let typed_err = try_compile_script_graph_json(
        r#"bpm: 120
lead = ((( broken
"#,
    )
    .expect_err("typed helper must reject syntax");
    assert_eq!(typed_err.to_string(), broken_err);

    let graph_json =
        compile_script_graph_json(PARITY_SONG_SOURCE).expect("off-RT graph compile succeeds");
    let typed_json =
        try_compile_script_graph_json(PARITY_SONG_SOURCE).expect("typed off-RT compile succeeds");
    let decoded = decode_precompiled_script_json(&graph_json).expect("valid payload JSON");
    let decoded_typed = decode_precompiled_script_json(&typed_json).expect("valid typed JSON");
    let direct_payload = compile_script_graph(PARITY_SONG_SOURCE).expect("direct payload compile");
    assert_eq!(decoded.schema_version, PRECOMPILED_SCRIPT_SCHEMA_VERSION);
    assert_eq!(
        decoded_typed.schema_version,
        PRECOMPILED_SCRIPT_SCHEMA_VERSION
    );
    assert_eq!(decoded.graph.bpm, 128.0);
    assert_eq!(decoded.graph.nodes.len(), direct_payload.graph.nodes.len());
    assert_eq!(
        decoded.graph.events.len(),
        direct_payload.graph.events.len()
    );

    let sample_pcm = synth_test_sample(2_048, 330.0);
    let mut rt_direct = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    let mut rt_precompiled = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    rt_direct.register_sample_pcm_with_aliases(
        "custom_hit.wav",
        "",
        &sample_pcm,
        SAMPLE_RATE_HZ,
        1,
    );
    rt_precompiled.register_sample_pcm_with_aliases(
        "custom_hit.wav",
        "",
        &sample_pcm,
        SAMPLE_RATE_HZ,
        1,
    );

    let summary_direct_json = rt_direct
        .load_script(PARITY_SONG_SOURCE)
        .expect("load_script succeeds");
    let summary_pre_json = rt_precompiled
        .load_compiled_graph(&graph_json, PARITY_SONG_SOURCE)
        .expect("load_compiled_graph succeeds");
    let sum_direct: WasmScriptLoadSummary =
        serde_json::from_str(&summary_direct_json).expect("valid direct summary");
    let sum_pre: WasmScriptLoadSummary =
        serde_json::from_str(&summary_pre_json).expect("valid precompiled summary");
    assert_eq!(sum_pre, sum_direct);
    assert_eq!(
        rt_precompiled.telemetry_manifest_json(),
        rt_direct.telemetry_manifest_json()
    );
    assert_eq!(
        rt_precompiled.list_tracks_json(),
        rt_direct.list_tracks_json()
    );
    assert_eq!(
        rt_precompiled.list_sections_json(),
        rt_direct.list_sections_json()
    );
    assert_eq!(
        rt_precompiled.list_macros_json(),
        rt_direct.list_macros_json()
    );

    assert!(rt_direct.set_selected_telemetry_track("lead"));
    assert!(rt_precompiled.set_selected_telemetry_track("lead"));

    let mut energy_sum = 0.0_f64;
    let mut total_frames = 0_usize;
    let mut telemetry_captures = 0_usize;

    for block in 0..PARITY_BLOCKS {
        let rendered_a = rt_direct.render_planar_in_place(WORKLET_QUANTUM_FRAMES);
        let rendered_b = rt_precompiled.render_planar_in_place(WORKLET_QUANTUM_FRAMES);
        assert_eq!(rendered_a, WORKLET_QUANTUM_FRAMES);
        assert_eq!(rendered_b, WORKLET_QUANTUM_FRAMES);

        let (left_a, right_a) = read_planar_output(&rt_direct, rendered_a);
        let (left_b, right_b) = read_planar_output(&rt_precompiled, rendered_b);
        assert_f32_slices_bit_exact(&left_b, &left_a, &format!("block {block} left PCM"));
        assert_f32_slices_bit_exact(&right_b, &right_a, &format!("block {block} right PCM"));

        for (&l, &r) in left_b.iter().zip(right_b.iter()) {
            energy_sum += f64::midpoint(f64::from(l) * f64::from(l), f64::from(r) * f64::from(r));
        }
        total_frames += rendered_b;

        if (block + 1) % TELEMETRY_STRIDE_BLOCKS == 0 {
            let telem_a = read_binary_telemetry(&mut rt_direct);
            let telem_b = read_binary_telemetry(&mut rt_precompiled);
            assert_f32_slices_bit_exact(&telem_b, &telem_a, &format!("block {block} telemetry768"));
            telemetry_captures += 1;
        }
    }

    let rms = ((energy_sum / (total_frames as f64)).sqrt()) as f32;
    assert!(
        rms > MIN_AUDIBLE_RMS,
        "expected audible multi-track output, got rms={rms}"
    );
    assert_eq!(telemetry_captures, PARITY_BLOCKS / TELEMETRY_STRIDE_BLOCKS);
}

#[test]
fn test_ml106c_live_click_free_immediate_and_bar_quantized_hot_swap_and_dedupe() {
    let json_a = compile_script_graph_json(SWAP_SONG_A).expect("compile SWAP_SONG_A");
    let json_b = compile_script_graph_json(SWAP_SONG_B).expect("compile SWAP_SONG_B");

    // 1. Immediate hot-swap (quantize_bars = 0.0) parity + click-free boundary + source dedupe.
    let mut rt_ref = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    let mut rt_pre = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    rt_ref.load_script(SWAP_SONG_A).expect("ref load A");
    let first_summary = rt_pre
        .load_compiled_graph(&json_a, SWAP_SONG_A)
        .expect("pre load A");

    let mut last_l = 0.0_f32;
    let mut last_r = 0.0_f32;
    for _ in 0..240 {
        let mut l_ref = [0.0_f32; WORKLET_QUANTUM_FRAMES];
        let mut r_ref = [0.0_f32; WORKLET_QUANTUM_FRAMES];
        let mut l_pre = [0.0_f32; WORKLET_QUANTUM_FRAMES];
        let mut r_pre = [0.0_f32; WORKLET_QUANTUM_FRAMES];
        rt_ref.render_planar_block(&mut l_ref, &mut r_ref);
        rt_pre.render_planar_block(&mut l_pre, &mut r_pre);
        last_l = l_pre[WORKLET_QUANTUM_FRAMES - 1];
        last_r = r_pre[WORKLET_QUANTUM_FRAMES - 1];
    }
    let beat_before_dedupe = rt_pre.current_beat();
    assert!(beat_before_dedupe > 0.5 && beat_before_dedupe < 3.5);

    // Echoed identical non-empty source must deduplicate without queueing a swap or resetting beat.
    let dup_summary = rt_pre
        .load_compiled_graph(&json_a, SWAP_SONG_A)
        .expect("duplicate load_compiled_graph succeeds");
    assert_eq!(dup_summary, first_summary);
    assert!(rt_pre.pending_bar_swap_beat() < 0.0);
    assert_eq!(
        rt_pre.current_beat().to_bits(),
        beat_before_dedupe.to_bits()
    );

    rt_ref
        .load_script_quantized(SWAP_SONG_B, 0.0)
        .expect("ref immediate swap B");
    rt_pre
        .load_compiled_graph_quantized(&json_b, SWAP_SONG_B, 0.0)
        .expect("pre immediate swap B");
    assert!(rt_pre.pending_bar_swap_beat() < 0.0);
    assert_eq!(rt_pre.bpm(), 136.0);

    let mut max_jump = 0.0_f32;
    let mut prev_l = last_l;
    let mut prev_r = last_r;
    for blk in 0..32 {
        let mut l_ref = [0.0_f32; WORKLET_QUANTUM_FRAMES];
        let mut r_ref = [0.0_f32; WORKLET_QUANTUM_FRAMES];
        let mut l_pre = [0.0_f32; WORKLET_QUANTUM_FRAMES];
        let mut r_pre = [0.0_f32; WORKLET_QUANTUM_FRAMES];
        rt_ref.render_planar_block(&mut l_ref, &mut r_ref);
        rt_pre.render_planar_block(&mut l_pre, &mut r_pre);
        assert_f32_slices_bit_exact(&l_pre, &l_ref, &format!("imm swap blk {blk} L"));
        assert_f32_slices_bit_exact(&r_pre, &r_ref, &format!("imm swap blk {blk} R"));
        for (&sl, &sr) in l_pre.iter().zip(r_pre.iter()) {
            max_jump = max_jump.max((sl - prev_l).abs()).max((sr - prev_r).abs());
            prev_l = sl;
            prev_r = sr;
        }
    }
    assert!(
        max_jump < MAX_HOT_SWAP_SAMPLE_JUMP,
        "immediate precompiled hot-swap clicked: max_jump={max_jump}"
    );

    // Empty source must NOT deduplicate across two distinct precompiled payloads.
    rt_pre
        .load_compiled_graph_quantized(&json_a, "", 0.0)
        .expect("empty source load A");
    assert_eq!(rt_pre.bpm(), 120.0);
    rt_pre
        .load_compiled_graph_quantized(&json_b, "", 0.0)
        .expect("empty source load B");
    assert_eq!(rt_pre.bpm(), 136.0);

    // 2. Auto bar-quantized swap via `load_compiled_graph` while running past beat 0.0.
    let mut rt_q_ref = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    let mut rt_q_pre = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    rt_q_ref.load_script(SWAP_SONG_A).expect("q_ref load A");
    rt_q_pre
        .load_compiled_graph(&json_a, SWAP_SONG_A)
        .expect("q_pre load A");

    let mut q_prev_l = 0.0_f32;
    let mut q_prev_r = 0.0_f32;
    for _ in 0..260 {
        rt_q_ref.render_planar_in_place(WORKLET_QUANTUM_FRAMES);
        rt_q_pre.render_planar_in_place(WORKLET_QUANTUM_FRAMES);
        let (lp, rp) = read_planar_output(&rt_q_pre, WORKLET_QUANTUM_FRAMES);
        q_prev_l = lp[WORKLET_QUANTUM_FRAMES - 1];
        q_prev_r = rp[WORKLET_QUANTUM_FRAMES - 1];
    }
    assert!(rt_q_pre.current_beat() > 1.0 && rt_q_pre.current_beat() < 3.0);

    rt_q_ref
        .load_script(SWAP_SONG_B)
        .expect("q_ref bar-quantized swap");
    rt_q_pre
        .load_compiled_graph(&json_b, SWAP_SONG_B)
        .expect("q_pre bar-quantized swap");
    assert_eq!(rt_q_pre.pending_bar_swap_beat(), 4.0);
    assert_eq!(
        rt_q_pre.pending_bar_swap_beat(),
        rt_q_ref.pending_bar_swap_beat()
    );

    let mut q_max_jump = 0.0_f32;
    let mut completed_swap = false;
    for blk in 0..700 {
        rt_q_ref.render_planar_in_place(WORKLET_QUANTUM_FRAMES);
        rt_q_pre.render_planar_in_place(WORKLET_QUANTUM_FRAMES);
        let (lr, rr) = read_planar_output(&rt_q_ref, WORKLET_QUANTUM_FRAMES);
        let (lp, rp) = read_planar_output(&rt_q_pre, WORKLET_QUANTUM_FRAMES);
        assert_f32_slices_bit_exact(&lp, &lr, &format!("bar-quantized blk {blk} L"));
        assert_f32_slices_bit_exact(&rp, &rr, &format!("bar-quantized blk {blk} R"));
        for (&sl, &sr) in lp.iter().zip(rp.iter()) {
            q_max_jump = q_max_jump
                .max((sl - q_prev_l).abs())
                .max((sr - q_prev_r).abs());
            q_prev_l = sl;
            q_prev_r = sr;
        }
        if rt_q_pre.pending_bar_swap_beat() < 0.0 {
            completed_swap = true;
        }
    }
    assert!(
        completed_swap,
        "bar-quantized swap must complete past beat 4.0"
    );
    assert_eq!(rt_q_pre.bpm(), 136.0);
    assert!(
        q_max_jump < MAX_HOT_SWAP_SAMPLE_JUMP,
        "bar-quantized precompiled swap clicked: q_max_jump={q_max_jump}"
    );
}

#[test]
fn test_ml106c_invalid_schema_bounds_and_malformed_json_preserve_playing_graph_bit_exact() {
    let valid_json = compile_script_graph_json(SWAP_SONG_A).expect("compile SWAP_SONG_A");
    let base_payload = decode_precompiled_script_json(&valid_json).expect("decode valid_json");

    let mut rt_clean = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    let mut rt_guarded = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    rt_clean
        .load_compiled_graph(&valid_json, SWAP_SONG_A)
        .expect("clean load");
    rt_guarded
        .load_compiled_graph(&valid_json, SWAP_SONG_A)
        .expect("guarded load");

    for _ in 0..16 {
        rt_clean.render_planar_in_place(WORKLET_QUANTUM_FRAMES);
        rt_guarded.render_planar_in_place(WORKLET_QUANTUM_FRAMES);
    }
    let beat_before = rt_guarded.current_beat();

    let wrong_schema_v0 = serde_json::to_string(&PrecompiledScriptPayload {
        schema_version: 0,
        ..base_payload.clone()
    })
    .expect("serialize schema v0");
    let wrong_schema_v2 = serde_json::to_string(&PrecompiledScriptPayload {
        schema_version: PRECOMPILED_SCRIPT_SCHEMA_VERSION + 1,
        ..base_payload.clone()
    })
    .expect("serialize schema v2");

    let mut neg_bpm = base_payload.clone();
    neg_bpm.graph.bpm = -128.0;
    let mut zero_bpm = base_payload.clone();
    zero_bpm.graph.bpm = 0.0;
    let mut huge_bpm = base_payload.clone();
    huge_bpm.graph.bpm = 9_999.0;
    let mut neg_loop = base_payload.clone();
    neg_loop.graph.loop_length_beats = -4.0;
    let mut zero_loop = base_payload.clone();
    zero_loop.graph.loop_length_beats = 0.0;
    let mut inverted_region = base_payload.clone();
    inverted_region.graph.loop_region_beats = Some((8.0, 4.0));
    let mut neg_region = base_payload.clone();
    neg_region.graph.loop_region_beats = Some((-2.0, 8.0));
    let mut neg_entry = base_payload.clone();
    neg_entry.graph.entry_beat = -0.5;

    let bad_json_cases = [
        String::new(),
        String::from("{not valid json"),
        String::from("{}"),
        String::from(r#"{"schema_version":1}"#),
        wrong_schema_v0,
        wrong_schema_v2,
        serde_json::to_string(&neg_bpm).expect("neg_bpm json"),
        serde_json::to_string(&zero_bpm).expect("zero_bpm json"),
        serde_json::to_string(&huge_bpm).expect("huge_bpm json"),
        serde_json::to_string(&neg_loop).expect("neg_loop json"),
        serde_json::to_string(&zero_loop).expect("zero_loop json"),
        serde_json::to_string(&inverted_region).expect("inverted_region json"),
        serde_json::to_string(&neg_region).expect("neg_region json"),
        serde_json::to_string(&neg_entry).expect("neg_entry json"),
        valid_json.replacen("\"bpm\":120.0", "\"bpm\":1e309", 1),
        valid_json.replacen(
            "\"loop_length_beats\":",
            "\"loop_length_beats\":1e309,\"_x\":",
            1,
        ),
    ];

    for (idx, bad_json) in bad_json_cases.iter().enumerate() {
        // Reject both with identical `SWAP_SONG_A` source AND with a fresh source string.
        assert!(
            rt_guarded
                .load_compiled_graph_quantized(bad_json, SWAP_SONG_A, 0.0)
                .is_err(),
            "case {idx} with same source must be rejected"
        );
        assert!(
            rt_guarded
                .load_compiled_graph(bad_json, SWAP_SONG_B)
                .is_err(),
            "case {idx} with new source must be rejected"
        );
    }

    // Directly test non-finite IEEE-754 floats (`NaN`, `±Infinity`) on `validate_precompiled_payload`.
    let mut nan_bpm = base_payload.clone();
    nan_bpm.graph.bpm = f64::NAN;
    assert!(validate_precompiled_payload(&mut nan_bpm).is_err());

    let mut inf_loop = base_payload.clone();
    inf_loop.graph.loop_length_beats = f64::INFINITY;
    assert!(validate_precompiled_payload(&mut inf_loop).is_err());

    let mut nan_region = base_payload.clone();
    nan_region.graph.loop_region_beats = Some((0.0, f64::NAN));
    assert!(validate_precompiled_payload(&mut nan_region).is_err());

    let mut bad_scale = base_payload.clone();
    bad_scale
        .graph
        .section_time_scales
        .insert(String::from("part_a"), f64::NEG_INFINITY);
    assert!(validate_precompiled_payload(&mut bad_scale).is_err());

    let mut nan_event = base_payload;
    nan_event.graph.events[0].time_in_beats = f64::NAN;
    assert!(validate_precompiled_payload(&mut nan_event).is_err());

    // Guarded runtime must remain 100% untouched and continue rendering bit-exact audio!
    assert_eq!(rt_guarded.bpm(), 120.0);
    assert_eq!(rt_guarded.current_beat().to_bits(), beat_before.to_bits());
    assert!(rt_guarded.pending_bar_swap_beat() < 0.0);

    for blk in 0..24 {
        rt_clean.render_planar_in_place(WORKLET_QUANTUM_FRAMES);
        rt_guarded.render_planar_in_place(WORKLET_QUANTUM_FRAMES);
        let (lc, rc) = read_planar_output(&rt_clean, WORKLET_QUANTUM_FRAMES);
        let (lg, rg) = read_planar_output(&rt_guarded, WORKLET_QUANTUM_FRAMES);
        assert_f32_slices_bit_exact(&lg, &lc, &format!("post-reject blk {blk} L"));
        assert_f32_slices_bit_exact(&rg, &rc, &format!("post-reject blk {blk} R"));
    }
}

#[test]
fn test_ml106c_precompiled_install_is_faster_than_full_load_script_on_stdlib_song() {
    let precompiled_json =
        compile_script_graph_json(STDLIB_BENCH_SONG).expect("compile stdlib benchmark song");

    // Warm up static tables and allocator pools once before timing.
    let mut warm_a = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    let mut warm_b = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    let sum_a: WasmScriptLoadSummary = serde_json::from_str(
        &warm_a
            .load_script_quantized(STDLIB_BENCH_SONG, 0.0)
            .expect("warmup load_script"),
    )
    .expect("parse sum_a");
    let sum_b: WasmScriptLoadSummary = serde_json::from_str(
        &warm_b
            .load_compiled_graph_quantized(&precompiled_json, STDLIB_BENCH_SONG, 0.0)
            .expect("warmup load_compiled_graph"),
    )
    .expect("parse sum_b");
    assert_eq!(sum_a, sum_b);
    assert!(sum_b.node_count >= 8 && sum_b.event_count >= 64);

    let mut full_load_ns = Vec::with_capacity(BENCH_ITERATIONS);
    let mut precompiled_install_ns = Vec::with_capacity(BENCH_ITERATIONS);

    for iter in 0..BENCH_ITERATIONS {
        let mut rt_full = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
        let mut rt_pre = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
        if iter % 2 == 0 {
            let t0 = Instant::now();
            rt_full
                .load_script_quantized(STDLIB_BENCH_SONG, 0.0)
                .expect("timed load_script");
            full_load_ns.push(t0.elapsed().as_nanos());

            let t1 = Instant::now();
            rt_pre
                .load_compiled_graph_quantized(&precompiled_json, STDLIB_BENCH_SONG, 0.0)
                .expect("timed load_compiled_graph");
            precompiled_install_ns.push(t1.elapsed().as_nanos());
        } else {
            let t1 = Instant::now();
            rt_pre
                .load_compiled_graph_quantized(&precompiled_json, STDLIB_BENCH_SONG, 0.0)
                .expect("timed load_compiled_graph");
            precompiled_install_ns.push(t1.elapsed().as_nanos());

            let t0 = Instant::now();
            rt_full
                .load_script_quantized(STDLIB_BENCH_SONG, 0.0)
                .expect("timed load_script");
            full_load_ns.push(t0.elapsed().as_nanos());
        }
    }

    full_load_ns.sort_unstable();
    precompiled_install_ns.sort_unstable();
    let median_full_ns = full_load_ns[BENCH_ITERATIONS / 2];
    let median_pre_ns = precompiled_install_ns[BENCH_ITERATIONS / 2];
    assert!(
        median_pre_ns < median_full_ns,
        "expected precompiled graph install ({median_pre_ns} ns) < full load_script ({median_full_ns} ns)"
    );
}
