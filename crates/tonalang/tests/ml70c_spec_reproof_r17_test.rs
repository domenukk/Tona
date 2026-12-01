//! `ML.70c` Round-17 Gate R regression suite covering `R17-F01` .. `R17-F05`:
//! - `R17-F01`: [`DrumMachineNode`] rapid `< 10 ms` same-note / choke-group retriggers never
//!   reset already-fading voices or allocate on the real-time audio thread (`voices <= 32`,
//!   `active_samples <= 64`, `0` RT heap allocations).
//! - `R17-F02`: [`AudioRuntime::update_parameter_live`] resolves inline FX chain stages,
//!   `DrumMachine` sub-pads (`"kick.gain"`), and `translate_runtime_param_updates` step-lock
//!   baselines (`"pad0_decay"`).
//! - `R17-F03`: Explicit modulation cable offsets (`wob * a + b -> node.param`) persist via
//!   `__cable_offset` even when `base + offset` clamps at build time, and clamp runtime
//!   `ModMapNode.center` updates to `[lower, upper]`.
//! - `R17-F04`: [`DrumMachineState`] supports `"gain"` / `"vol"` / `"pan"` / `"spread"` and
//!   sanitizes `NaN` / `±Inf` across kit and per-pad fields during state hydration.
//! - `R17-F05`: Named-node `>` pipes (`wob > syn.nonexistent_port`, `syn > rev.nonexistent_port`)
//!   emit `SEVERITY_ERROR` diagnostics on unknown target ports at top level and inside `#section`.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::Arc,
};

use audio_engine::{
    buffer_pool::AudioBufferPool,
    data_model::NodeState,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphMessage, GraphNode, ProcessContext},
    modules::drum_machine::{
        DrumMachineNode, DrumMachineState, NOTE_CLOSED_HAT_1, NOTE_KICK, NOTE_SNARE, PadParams,
    },
};
use tonalang::{
    compile, compile_to_serialized_graph,
    runtime::AudioRuntime,
    types::{CompiledGraph, constants::SEVERITY_ERROR},
};

struct ScopedRtTrackingAllocator;

#[global_allocator]
static GLOBAL_ALLOC: ScopedRtTrackingAllocator = ScopedRtTrackingAllocator;

thread_local! {
    static TRACK_THREAD_ALLOCS: Cell<bool> = const { Cell::new(false) };
    static THREAD_ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

fn record_scoped_rt_alloc() {
    if TRACK_THREAD_ALLOCS.try_with(Cell::get) == Ok(true)
        && THREAD_ALLOC_COUNT.try_with(|c| c.set(c.get() + 1)).is_err()
    {}
}

// SAFETY: Delegates all allocation operations directly to `std::alloc::System` while updating
// thread-local counters only on threads that explicitly opt into RT allocation tracking.
unsafe impl GlobalAlloc for ScopedRtTrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_scoped_rt_alloc();
        // SAFETY: Forwards `layout` unchanged to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Forwards `(ptr, layout)` unchanged to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_scoped_rt_alloc();
        // SAFETY: Forwards `layout` unchanged to `System::alloc_zeroed`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record_scoped_rt_alloc();
        // SAFETY: Forwards `(ptr, layout, new_size)` unchanged to `System::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

const SR_48K: f32 = 48_000.0;
const BLOCK_64: usize = 64;
const STEREO_CH: usize = 2;
const MONO_CH: usize = 1;
const WARMUP_BLOCKS: usize = 8;
const RT_SYNTH_BLOCKS: usize = 256;
const RT_SAMPLE_BLOCKS: usize = 160;
const RETRIGGER_STRIDE_BLOCKS: usize = 4;
const KICK_SNARE_STRIDE_BLOCKS: usize = 8;
const MAX_SYNTH_VOICES_CAP: u32 = 32;
const MAX_SAMPLE_VOICES_CAP: u32 = 64;
const SAMPLE_LEN_FRAMES: usize = 24_000;

const MIDI_CH_0: u8 = 0;
const TIMING_0: u32 = 0;
const TIMING_4: u32 = 4;
const TIMING_8: u32 = 8;
const TIMING_16: u32 = 16;
const TIMING_32: u32 = 32;
const VEL_HIGH: f32 = 0.90;
const VEL_HAT: f32 = 0.78;
const MOD_GAIN_BASE: f32 = 0.70;
const MOD_GAIN_DEPTH: f32 = 0.20;
const MOD_PHASE_STEP: f32 = 0.10;

const FRAMES_50MS: usize = 2_400;
const FRAMES_100MS: usize = 4_800;
const FRAMES_150MS: usize = 7_200;
const FRAMES_250MS: usize = 12_000;
const FRAMES_400MS: usize = 19_200;
const FRAMES_500MS: usize = 24_000;
const FRAMES_750MS: usize = 36_000;
const FRAMES_1000MS: usize = 48_000;
const FRAMES_2000MS: usize = 96_000;
const FRAMES_2250MS: usize = 108_000;

const LIVE_LPF_CUTOFF_HZ: f32 = 220.0;
const MAX_DARK_HF_RATIO: f32 = 0.45;
const MIN_AUDIBLE_RMS: f32 = 0.01;
const MIN_TAIL_RMS: f32 = 0.008;
const MAX_MUTED_RMS: f32 = 1.0e-5;
const LIVE_DECAY_1800MS_SI: f32 = 1.8;
const LIVE_DECAY_900MS_SI: f32 = 0.9;
const EXPECTED_NORM_DECAY_090: f32 = 0.90;
const EXPECTED_NORM_DECAY_045: f32 = 0.45;
const EXPECTED_HI_OFFSET_CENTER: f32 = 0.50;
const EXPECTED_LO_OFFSET_CENTER: f32 = 0.40;
const EXPECTED_UPPER_CLAMP_100: f32 = 1.00;
const EXPECTED_LOWER_CLAMP_000: f32 = 0.00;
const LIVE_REV_MIX_HIGH: f32 = 0.95;
const LIVE_REV_MIX_MID: f32 = 0.30;
const LIVE_AMP_GAIN_LOW: f32 = 0.10;
const LIVE_AMP_GAIN_MID: f32 = 0.60;
const STATE_TEST_GAIN: f32 = 0.35;
const STATE_TEST_VOL_ALIAS: f32 = 0.42;
const STATE_TEST_PAN: f32 = -0.35;
const STATE_TEST_SPREAD: f32 = 0.65;
const STATE_TEST_MASTER_TUNE: f32 = 0.62;
const PARAM_TOL: f32 = 1.0e-4;

fn measure_thread_allocs<F: FnOnce()>(f: F) -> usize {
    THREAD_ALLOC_COUNT.with(|c| c.set(0));
    TRACK_THREAD_ALLOCS.with(|t| t.set(true));
    f();
    TRACK_THREAD_ALLOCS.with(|t| t.set(false));
    THREAD_ALLOC_COUNT.with(Cell::get)
}

#[must_use]
fn find_input_idx(node: &dyn GraphNode, port_name: &str) -> usize {
    node.definition()
        .inputs
        .iter()
        .position(|p| p.name == port_name)
        .unwrap_or_else(|| panic!("Missing input port `{port_name}`"))
}

#[must_use]
fn rms_slice(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn hf_diff_rms(samples: &[f32]) -> f32 {
    if samples.len() < 2 {
        return 0.0;
    }
    let sum_sq: f64 = samples
        .windows(2)
        .map(|w| {
            let d = f64::from(w[1]) - f64::from(w[0]);
            d * d
        })
        .sum();
    (sum_sq / ((samples.len() - 1) as f64)).sqrt() as f32
}

#[must_use]
fn compile_clean_graph(source: &str) -> CompiledGraph {
    let res = compile(source);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics, got: {:?}",
        res.diagnostics
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected compiled graph"))
}

#[must_use]
fn first_mod_map_center(rt: &AudioRuntime) -> f32 {
    for id in rt.context.state.node_id_to_dense.keys() {
        let Some(&dense) = rt.context.state.node_id_to_dense.get(id) else {
            continue;
        };
        let Some(Some(node)) = rt.context.state.nodes.get(dense) else {
            continue;
        };
        if matches!(node.definition().name.as_str(), "Mod Map" | "ModMap") {
            return node
                .get_parameter("center")
                .and_then(|v| v.as_control())
                .unwrap_or(f32::NAN);
        }
    }
    f32::NAN
}

fn warmup_drum_block(
    drum: &mut DrumMachineNode,
    pool: &mut AudioBufferPool,
    ctx: &ProcessContext,
    midi_idx: usize,
    gain_idx: usize,
) {
    let mut batch = drum.create_input_batch(pool);
    let mut mv = pool.get_midi_buffer();
    for &(timing, note, velocity) in &[
        (TIMING_0, NOTE_KICK, VEL_HIGH),
        (TIMING_8, NOTE_SNARE, VEL_HIGH),
        (TIMING_16, NOTE_CLOSED_HAT_1, VEL_HAT),
    ] {
        mv.push(TimedMidiEvent {
            timing,
            event: MidiEvent::NoteOn {
                channel: MIDI_CH_0,
                note,
                velocity,
            },
        });
    }
    batch.set(midi_idx, DataValue::Midi(mv), pool);
    let mut gb = pool.get_audio_buffer_zeroed(BLOCK_64, MONO_CH);
    gb.as_raw_mut().fill(MOD_GAIN_BASE);
    batch.set(gain_idx, DataValue::Audio(gb), pool);
    let out = drum.process_buffer(batch, BLOCK_64, pool, ctx);
    out.return_to_pool(pool);
}

#[test]
fn r17_f01_drum_machine_rapid_retrigger_zero_rt_allocs_and_bounded_voices() {
    let mut pool = AudioBufferPool::new();
    let mut drum = DrumMachineNode::new();
    drum.activate(f64::from(SR_48K), BLOCK_64);
    let midi_idx = find_input_idx(&drum, "midi");
    let gain_idx = find_input_idx(&drum, "gain");
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);

    for _ in 0..WARMUP_BLOCKS {
        warmup_drum_block(&mut drum, &mut pool, &ctx, midi_idx, gain_idx);
    }

    let mut max_synth_voices = 0_u32;
    let mut non_finite = 0_usize;
    let mut energy = 0.0_f64;
    let synth_rt_allocs = measure_thread_allocs(|| {
        for blk in 0..RT_SYNTH_BLOCKS {
            let mut batch = drum.create_input_batch(&mut pool);
            if blk % RETRIGGER_STRIDE_BLOCKS == 0 {
                let mut mv = pool.get_midi_buffer();
                mv.push(TimedMidiEvent {
                    timing: TIMING_0,
                    event: MidiEvent::NoteOn {
                        channel: MIDI_CH_0,
                        note: if blk % KICK_SNARE_STRIDE_BLOCKS == 0 {
                            NOTE_KICK
                        } else {
                            NOTE_SNARE
                        },
                        velocity: VEL_HIGH,
                    },
                });
                mv.push(TimedMidiEvent {
                    timing: TIMING_32,
                    event: MidiEvent::NoteOn {
                        channel: MIDI_CH_0,
                        note: NOTE_CLOSED_HAT_1,
                        velocity: VEL_HAT,
                    },
                });
                batch.set(midi_idx, DataValue::Midi(mv), &mut pool);
            }
            let mut gb = pool.get_audio_buffer_zeroed(BLOCK_64, MONO_CH);
            for (f, s) in gb.as_raw_mut().iter_mut().enumerate() {
                *s = MOD_GAIN_BASE + MOD_GAIN_DEPTH * ((f as f32) * MOD_PHASE_STEP).sin();
            }
            batch.set(gain_idx, DataValue::Audio(gb), &mut pool);
            let out = drum.process_buffer(batch, BLOCK_64, &mut pool, &ctx);
            if let Some(DataValue::Audio(buf)) = out.get(0) {
                non_finite += buf.as_raw().iter().filter(|s| !s.is_finite()).count();
                energy += buf
                    .as_raw()
                    .iter()
                    .map(|&v| f64::from(v) * f64::from(v))
                    .sum::<f64>();
            }
            out.return_to_pool(&mut pool);
            max_synth_voices = max_synth_voices.max(drum.active_voices());
        }
    });
    let synth_rms = (energy / ((RT_SYNTH_BLOCKS * BLOCK_64 * STEREO_CH) as f64)).sqrt() as f32;
    assert_eq!(non_finite, 0, "Expected 0 non-finite drum samples");
    assert!(synth_rms > MIN_AUDIBLE_RMS, "Expected audible drum output");
    assert_eq!(
        synth_rt_allocs, 0,
        "DrumMachineNode synth retrigger storm allocated on RT thread ({synth_rt_allocs} allocs)"
    );
    assert!(
        max_synth_voices <= MAX_SYNTH_VOICES_CAP,
        "Expected synth voices <= {MAX_SYNTH_VOICES_CAP}, got {max_synth_voices}"
    );

    drum.reset();
    let sample_pcm: Vec<f32> = (0..SAMPLE_LEN_FRAMES)
        .map(|i| ((i as f32) * MOD_PHASE_STEP).sin() * VEL_HAT)
        .collect();
    drum.handle_message(GraphMessage::LoadSample {
        note: NOTE_CLOSED_HAT_1,
        data: Arc::new(sample_pcm),
        channels: Some(MONO_CH),
        sample_rate: Some(SR_48K),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: MIDI_CH_0,
    });
    for _ in 0..WARMUP_BLOCKS {
        warmup_drum_block(&mut drum, &mut pool, &ctx, midi_idx, gain_idx);
    }
    let mut max_sample_voices = 0_u32;
    let sample_rt_allocs = measure_thread_allocs(|| {
        for _ in 0..RT_SAMPLE_BLOCKS {
            let mut batch = drum.create_input_batch(&mut pool);
            let mut mv = pool.get_midi_buffer();
            mv.push(TimedMidiEvent {
                timing: TIMING_0,
                event: MidiEvent::NoteOn {
                    channel: MIDI_CH_0,
                    note: NOTE_CLOSED_HAT_1,
                    velocity: VEL_HAT,
                },
            });
            batch.set(midi_idx, DataValue::Midi(mv), &mut pool);
            let out = drum.process_buffer(batch, BLOCK_64, &mut pool, &ctx);
            out.return_to_pool(&mut pool);
            max_sample_voices = max_sample_voices.max(drum.active_voices());
        }
    });
    assert_eq!(sample_rt_allocs, 0, "Sample retrigger storm allocated");
    assert!(max_sample_voices <= MAX_SAMPLE_VOICES_CAP);
}

#[test]
fn r17_f02_update_parameter_live_resolves_chained_fx_and_drum_subpads() {
    let noise_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        noise = Noise(gain: -6db).lpf(cutoff: 4000hz)\n\
        #s1 2bars {\n    noise [x:2bars]\n}\n\
        song {\n    #s1\n}\n";

    let mut rt_track = AudioRuntime::new(SR_48K);
    rt_track.load_graph(compile_clean_graph(noise_src), false);
    rt_track.play();
    let (n_bright, _) = rt_track.process_block(FRAMES_250MS);
    let hf_bright = hf_diff_rms(&n_bright[FRAMES_50MS..]);
    rt_track.update_parameter_live("noise", "cutoff", LIVE_LPF_CUTOFF_HZ);
    let (_, _) = rt_track.process_block(FRAMES_100MS);
    let (n_dark_track, _) = rt_track.process_block(FRAMES_250MS);
    let hf_dark_track = hf_diff_rms(&n_dark_track);

    let mut rt_stage = AudioRuntime::new(SR_48K);
    rt_stage.load_graph(compile_clean_graph(noise_src), false);
    rt_stage.play();
    let (_, _) = rt_stage.process_block(FRAMES_250MS);
    rt_stage.update_parameter_live("noise.lpf", "cutoff", LIVE_LPF_CUTOFF_HZ);
    let (_, _) = rt_stage.process_block(FRAMES_100MS);
    let (n_dark_stage, _) = rt_stage.process_block(FRAMES_250MS);
    let hf_dark_stage = hf_diff_rms(&n_dark_stage);

    let lead_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        lead = Saw(cutoff: 18khz, env_mod: 0).lpf(cutoff: 4000hz)\n\
        #s1 2bars {\n    lead [C3:2bars]\n}\n\
        song {\n    #s1\n}\n";
    let mut rt_lead = AudioRuntime::new(SR_48K);
    rt_lead.load_graph(compile_clean_graph(lead_src), false);
    rt_lead.play();
    let (l_bright, _) = rt_lead.process_block(FRAMES_250MS);
    let l_hf_bright = hf_diff_rms(&l_bright[FRAMES_50MS..]);
    rt_lead.update_parameter_live("lead.lpf", "cutoff", LIVE_LPF_CUTOFF_HZ);
    let (_, _) = rt_lead.process_block(FRAMES_100MS);
    let (l_dark_stage, _) = rt_lead.process_block(FRAMES_250MS);
    let l_hf_dark = hf_diff_rms(&l_dark_stage);

    assert!(
        hf_dark_track < hf_bright * MAX_DARK_HF_RATIO
            && hf_dark_stage < hf_bright * MAX_DARK_HF_RATIO
            && l_hf_dark < l_hf_bright * MAX_DARK_HF_RATIO,
        "Chained FX live cutoff failed: noise({hf_bright:.5} -> {hf_dark_track:.5}, {hf_dark_stage:.5}), lead({l_hf_bright:.5} -> {l_hf_dark:.5})"
    );

    let kit_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        drums = Drum(gain: 0db)\n\
        #s1 2bars {\n    drums [x x x(gain: -12db) x x x x x]\n}\n\
        song {\n    #s1\n}\n";
    let mut rt_kit = AudioRuntime::new(SR_48K);
    rt_kit.load_graph(compile_clean_graph(kit_src), false);
    rt_kit.play();
    let (pre_l, _) = rt_kit.process_block(FRAMES_250MS);
    assert!(rms_slice(&pre_l) > MIN_AUDIBLE_RMS);
    rt_kit.update_parameter_live("drums", "kick.gain", EXPECTED_LOWER_CLAMP_000);
    let (_, _) = rt_kit.process_block(FRAMES_750MS);
    let (post_l, post_r) = rt_kit.process_block(FRAMES_1000MS);
    assert!(
        rms_slice(&post_l).max(rms_slice(&post_r)) < MAX_MUTED_RMS,
        "Sub-pad live mute did not silence kick"
    );

    let voice_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        kick = Drum(#kick, decay: 80ms)\n\
        #s1 2bars {\n    kick [x _ x(decay: 40ms) x x _ x _]\n}\n\
        song {\n    #s1\n}\n";
    let mut rt_voice = AudioRuntime::new(SR_48K);
    rt_voice.load_graph(compile_clean_graph(voice_src), false);
    rt_voice.play();
    rt_voice.update_parameter_live("kick", "decay", LIVE_DECAY_900MS_SI);
    let decay_900ms = rt_voice
        .name_to_node_id
        .get("kick")
        .and_then(|id| rt_voice.context.state.node_id_to_dense.get(id))
        .and_then(|&d| rt_voice.context.state.nodes.get(d))
        .and_then(Option::as_ref)
        .and_then(|n| n.get_parameter("pad0_decay"))
        .and_then(|v| v.as_control())
        .unwrap_or(f32::NAN);
    assert!((decay_900ms - EXPECTED_NORM_DECAY_045).abs() < PARAM_TOL);

    rt_voice.update_parameter_live("kick", "decay", LIVE_DECAY_1800MS_SI);
    let (_, _) = rt_voice.process_block(FRAMES_2000MS);
    let (bar2_hit, _) = rt_voice.process_block(FRAMES_500MS);
    let decay_after_lock = rt_voice
        .name_to_node_id
        .get("kick")
        .and_then(|id| rt_voice.context.state.node_id_to_dense.get(id))
        .and_then(|&d| rt_voice.context.state.nodes.get(d))
        .and_then(Option::as_ref)
        .and_then(|n| n.get_parameter("pad0_decay"))
        .and_then(|v| v.as_control())
        .unwrap_or(f32::NAN);
    assert!(
        (decay_after_lock - EXPECTED_NORM_DECAY_090).abs() < PARAM_TOL
            && rms_slice(&bar2_hit[FRAMES_150MS..FRAMES_400MS]) > MIN_TAIL_RMS,
        "Step-lock release overwrote live pad0_decay: got {decay_after_lock}"
    );
}

#[test]
fn r17_f03_mod_map_cable_offset_persists_across_boundary_clamps() {
    let src_hi = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = Saw(gain: -6db)\n\
        rev = Reverb(mix: 0.9)\n\
        syn > rev > out\n\
        wob = Lfo(rate: 4hz, depth: 0.5, shape: #sine)\n\
        wob * 0.2 + 0.2 -> rev.mix\n\
        #s1 1bar {\n    syn [C3:1bar]\n}\n\
        #s2 1bar {\n    rev.mix = 0.3\n    syn [C3:1bar]\n}\n\
        song {\n    #s1\n    #s2\n}\n";
    let mut rt_hi = AudioRuntime::new(SR_48K);
    rt_hi.load_graph(compile_clean_graph(src_hi), false);
    rt_hi.play();
    let (_, _) = rt_hi.process_block(FRAMES_2250MS);
    let hi_center = first_mod_map_center(&rt_hi);
    assert!(
        (hi_center - EXPECTED_HI_OFFSET_CENTER).abs() < PARAM_TOL,
        "Expected rev.mix ModMap center 0.50 after boundary clamp, got {hi_center}"
    );
    rt_hi.update_parameter_live("rev", "mix", LIVE_REV_MIX_HIGH);
    assert!(
        (first_mod_map_center(&rt_hi) - EXPECTED_UPPER_CLAMP_100).abs() < PARAM_TOL,
        "Expected rev.mix ModMap center clamped at 1.00"
    );
    rt_hi.update_parameter_live("rev", "mix", LIVE_REV_MIX_MID);
    assert!((first_mod_map_center(&rt_hi) - EXPECTED_HI_OFFSET_CENTER).abs() < PARAM_TOL);

    let src_lo = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = Saw(gain: -6db)\n\
        amp = Gain(gain: 0.0)\n\
        syn > amp > out\n\
        wob = Lfo(rate: 4hz, depth: 0.5, shape: #sine)\n\
        wob * 0.3 - 0.2 -> amp.gain\n\
        #s1 1bar {\n    syn [C3:1bar]\n}\n\
        #s2 1bar {\n    amp.gain = 0.6\n    syn [C3:1bar]\n}\n\
        song {\n    #s1\n    #s2\n}\n";
    let mut rt_lo = AudioRuntime::new(SR_48K);
    rt_lo.load_graph(compile_clean_graph(src_lo), false);
    rt_lo.play();
    let (_, _) = rt_lo.process_block(FRAMES_2250MS);
    let lo_center = first_mod_map_center(&rt_lo);
    assert!(
        (lo_center - EXPECTED_LO_OFFSET_CENTER).abs() < PARAM_TOL,
        "Expected amp.gain ModMap center 0.40 after lower clamp, got {lo_center}"
    );
    rt_lo.update_parameter_live("amp", "gain", LIVE_AMP_GAIN_LOW);
    assert!(
        (first_mod_map_center(&rt_lo) - EXPECTED_LOWER_CLAMP_000).abs() < PARAM_TOL,
        "Expected amp.gain ModMap center clamped at 0.00"
    );
    rt_lo.update_parameter_live("amp", "gain", LIVE_AMP_GAIN_MID);
    assert!((first_mod_map_center(&rt_lo) - EXPECTED_LO_OFFSET_CENTER).abs() < PARAM_TOL);
}

#[test]
fn r17_f04_drum_machine_state_gain_pan_spread_and_nan_hydration() {
    let mut state = DrumMachineState::default();
    state.set_parameter("gain", DataValue::Control(STATE_TEST_GAIN));
    assert_eq!(
        state.get_parameter("gain").and_then(|v| v.as_control()),
        Some(STATE_TEST_GAIN),
        "DrumMachineState must round-trip `gain`"
    );
    state.set_parameter("vol", DataValue::Control(STATE_TEST_VOL_ALIAS));
    assert_eq!(
        state.get_parameter("volume").and_then(|v| v.as_control()),
        Some(STATE_TEST_VOL_ALIAS)
    );
    state.set_parameter("pan", DataValue::Control(STATE_TEST_PAN));
    state.set_parameter("spread", DataValue::Control(STATE_TEST_SPREAD));
    state.set_parameter("master_tune", DataValue::Control(STATE_TEST_MASTER_TUNE));

    let json = serde_json::to_string(&state)
        .unwrap_or_else(|e| panic!("Serialize DrumMachineState failed: {e}"));
    let restored: DrumMachineState = serde_json::from_str(&json)
        .unwrap_or_else(|e| panic!("Deserialize DrumMachineState failed: {e}"));

    let mut drum = DrumMachineNode::new();
    drum.activate(f64::from(SR_48K), BLOCK_64);
    drum.handle_message(GraphMessage::Custom(Arc::new(restored)));
    assert_eq!(
        drum.get_parameter("gain").and_then(|v| v.as_control()),
        Some(STATE_TEST_VOL_ALIAS)
    );
    assert_eq!(
        drum.get_parameter("pan").and_then(|v| v.as_control()),
        Some(STATE_TEST_PAN)
    );
    assert_eq!(
        drum.get_parameter("spread").and_then(|v| v.as_control()),
        Some(STATE_TEST_SPREAD)
    );

    let mut bad_state = DrumMachineState::default();
    bad_state.master_tune = f32::NAN;
    bad_state.pads = core::array::from_fn(|_| PadParams {
        gain: f32::NAN,
        pan: f32::NAN,
        pitch: f32::NAN,
        decay: f32::INFINITY,
        tone: f32::NEG_INFINITY,
        noise: f32::NAN,
        comp: f32::INFINITY,
        snap: f32::NAN,
        fine: f32::NAN,
        choke: f32::NAN,
        model: f32::NAN,
        slice_start: f32::NAN,
        slice_len: f32::NAN,
    });
    bad_state.pads[1].gain = f32::INFINITY;
    drum.handle_message(GraphMessage::Custom(Arc::new(bad_state)));

    let midi_idx = find_input_idx(&drum, "midi");
    let num_out = drum.definition().outputs.len();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);
    let mut mv = pool.get_midi_buffer();
    for &(timing, note) in &[
        (TIMING_0, NOTE_KICK),
        (TIMING_4, NOTE_SNARE),
        (TIMING_8, NOTE_CLOSED_HAT_1),
    ] {
        mv.push(TimedMidiEvent {
            timing,
            event: MidiEvent::NoteOn {
                channel: MIDI_CH_0,
                note,
                velocity: VEL_HIGH,
            },
        });
    }
    let mut batch = drum.create_input_batch(&mut pool);
    batch.set(midi_idx, DataValue::Midi(mv), &mut pool);
    let outputs = drum.process_buffer(batch, BLOCK_64, &mut pool, &ctx);
    let mut non_finite = 0_usize;
    for out_idx in 0..num_out {
        if let Some(DataValue::Audio(buf)) = outputs.get(out_idx) {
            non_finite += buf.as_raw().iter().filter(|s| !s.is_finite()).count();
        }
    }
    outputs.return_to_pool(&mut pool);
    assert_eq!(non_finite, 0, "NaN DrumMachineState poisoned audio output");
    assert!(
        drum.get_parameter("master_tune")
            .and_then(|v| v.as_control())
            .is_some_and(f32::is_finite),
        "Expected finite master_tune after sanitizing NaN DrumMachineState"
    );
}

#[test]
fn r17_f05_routing_pipe_gt_rejects_unknown_target_ports() {
    let gt_mod_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = Saw()\n\
        wob = Lfo(rate: 4hz)\n\
        wob > syn.nonexistent_port\n\
        #s1 1bar {\n    syn [C3:1bar]\n}\n\
        song {\n    #s1\n}\n";
    let res_mod = compile(gt_mod_src);
    assert!(
        res_mod
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("nonexistent_port")),
        "Expected SEVERITY_ERROR on `wob > syn.nonexistent_port`, got: {:?}",
        res_mod.diagnostics
    );
    if let Some(ref g) = res_mod.graph {
        let (sg, name_to_id) = compile_to_serialized_graph(g);
        let wob_id = name_to_id.get("wob").copied();
        let syn_id = name_to_id.get("syn").copied();
        let bad_wires = sg
            .wires
            .iter()
            .filter(|w| {
                Some(w.source_node) == wob_id
                    && Some(w.target_node) == syn_id
                    && matches!(w.target_port.as_str(), "midi" | "in" | "input")
            })
            .count();
        assert_eq!(bad_wires, 0, "Unknown mod port must not wire to midi/in");
    }

    let gt_aud_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = Saw()\n\
        rev = Reverb(mix: 0.3)\n\
        syn > rev.nonexistent_port\n\
        rev > out\n\
        #s1 1bar {\n    syn [C3:1bar]\n}\n\
        song {\n    #s1\n}\n";
    let res_aud = compile(gt_aud_src);
    assert!(
        res_aud
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("nonexistent_port")),
        "Expected SEVERITY_ERROR on `syn > rev.nonexistent_port`, got: {:?}",
        res_aud.diagnostics
    );

    let sec_gt_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = Saw()\n\
        rev = Reverb(mix: 0.3)\n\
        rev > out\n\
        #s1 1bar {\n    syn > rev.nonexistent_port\n    syn [C3:1bar]\n}\n\
        song {\n    #s1\n}\n";
    let res_sec = compile(sec_gt_src);
    assert!(
        res_sec
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("nonexistent_port")),
        "Expected SEVERITY_ERROR on `#section` `syn > rev.nonexistent_port`, got: {:?}",
        res_sec.diagnostics
    );

    let valid_sc_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        kick = Drum(#kick)\n\
        comp = Compressor(ratio: 4.0)\n\
        syn = Saw()\n\
        syn > comp > out\n\
        kick > comp.sidechain\n\
        #s1 1bar {\n    kick [x _ x _]\n    syn [C3:1bar]\n}\n\
        song {\n    #s1\n}\n";
    let res_valid = compile(valid_sc_src);
    assert!(
        res_valid
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "Valid `kick > comp.sidechain` must not error: {:?}",
        res_valid.diagnostics
    );
}
