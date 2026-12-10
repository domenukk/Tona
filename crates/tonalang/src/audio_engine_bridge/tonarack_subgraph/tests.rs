use audio_engine::events::{MidiEvent, TimedMidiEvent};
use tona_studio_protocol::tonarack_patch::{
    TONARACK_PATCH_SCHEMA_VERSION, TonaRackMacroTargetSpec, TonaRackPatchNodeSpec,
    TonaRackPatchWireSpec,
};

use super::*;

fn sample_synth_filter_patch_json(cutoff_hz: f32) -> String {
    let mut filter_params = BTreeMap::new();
    filter_params.insert(String::from("cutoff"), cutoff_hz);
    filter_params.insert(String::from("resonance"), 0.25);

    let mut macros = BTreeMap::new();
    macros.insert(
        String::from("wobble"),
        vec![TonaRackMacroTargetSpec {
            node: String::from("filt"),
            param: String::from("cutoff"),
        }],
    );

    let spec = TonaRackPatchSpec {
        version: TONARACK_PATCH_SCHEMA_VERSION,
        nodes: vec![
            TonaRackPatchNodeSpec {
                id: String::from("synth"),
                module: String::from("PolySynth"),
                params: BTreeMap::new(),
                sample_path: None,
                position: Some([0.0, 0.0]),
            },
            TonaRackPatchNodeSpec {
                id: String::from("filt"),
                module: String::from("Ladder Filter"),
                params: filter_params,
                sample_path: None,
                position: Some([280.0, 0.0]),
            },
            TonaRackPatchNodeSpec {
                id: String::from("out"),
                module: String::from("Output"),
                params: BTreeMap::new(),
                sample_path: None,
                position: Some([560.0, 0.0]),
            },
        ],
        wires: vec![
            TonaRackPatchWireSpec {
                from_node: String::from("synth"),
                from_port: String::from("out"),
                to_node: String::from("filt"),
                to_port: String::from("in"),
            },
            TonaRackPatchWireSpec {
                from_node: String::from("filt"),
                from_port: String::from("out"),
                to_node: String::from("out"),
                to_port: String::from("in"),
            },
        ],
        macros,
    };
    serde_json::to_string(&spec).expect("serialize test patch")
}

fn render_rms(node: &mut TonaRackSubgraphNode, blocks: usize) -> f32 {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(DEFAULT_SAMPLE_RATE_HZ as f32, STEREO_CHANNELS, 10_000);
    let mut sum_sq = 0.0_f64;
    let mut count = 0usize;
    for _ in 0..blocks {
        let mut out = node.process_buffer(DataBatch::new(Vec::new()), 128, &mut pool, &ctx);
        for val in out.drain_all() {
            if let DataValue::Audio(buf) = val {
                for &s in buf.as_raw() {
                    sum_sq += f64::from(s) * f64::from(s);
                    count += 1;
                }
                buf.recycle(&mut pool);
            }
        }
    }
    if count == 0 {
        0.0
    } else {
        libm::sqrt(sum_sq / count as f64) as f32
    }
}

#[test]
fn inline_patch_renders_midi_and_responds_to_macro_and_node_automation() {
    let patch = sample_synth_filter_patch_json(180.0);
    let mut dark = TonaRackSubgraphNode::new(Some(&patch));
    dark.activate(DEFAULT_SAMPLE_RATE_HZ, 256);
    assert!(dark.has_active_patch());
    let note_on = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.9,
        },
    };
    dark.handle_midi_event(note_on);
    let dark_rms = render_rms(&mut dark, 12);
    assert!(
        dark_rms > 1e-4,
        "inline TonaRack patch must produce audible output on NoteOn, got rms={dark_rms}"
    );

    let mut bright_macro = TonaRackSubgraphNode::new(Some(&patch));
    bright_macro.activate(DEFAULT_SAMPLE_RATE_HZ, 256);
    bright_macro.set_parameter("wobble", DataValue::Control(14_000.0));
    bright_macro.handle_midi_event(note_on);
    let macro_rms = render_rms(&mut bright_macro, 12);
    assert!(
        macro_rms > dark_rms * 1.15,
        "macro automation `wobble` must open filter cutoff (dark={dark_rms}, macro={macro_rms})"
    );

    let mut bright_direct = TonaRackSubgraphNode::new(Some(&patch));
    bright_direct.activate(DEFAULT_SAMPLE_RATE_HZ, 256);
    bright_direct.set_parameter("filt__cutoff", DataValue::Control(14_000.0));
    bright_direct.handle_midi_event(note_on);
    let direct_rms = render_rms(&mut bright_direct, 12);
    assert!(
        direct_rms > dark_rms * 1.15,
        "direct `<node>__<param>` automation must open filter cutoff (dark={dark_rms}, direct={direct_rms})"
    );
}

#[test]
fn default_embedded_patch_sounds_warm_stereo_and_clean() {
    let mut node = TonaRackSubgraphNode::new(None);
    node.activate(DEFAULT_SAMPLE_RATE_HZ, 256);
    assert!(node.has_active_patch());

    // Must stay dead silent before any MIDI notes arrive (no self-playing internal sequencers).
    let idle_rms = render_rms(&mut node, 6);
    assert!(
        idle_rms < 1e-6,
        "default embedded plugin patch must not self-play before NoteOn (rms={idle_rms})"
    );

    // Play a warm C minor 7 chord (C3, G3, Bb3, Eb4) and inspect headroom, DC, and stereo width.
    for midi_note in [48u8, 55, 58, 63] {
        node.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: midi_note,
                velocity: 0.78,
            },
        });
    }
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(DEFAULT_SAMPLE_RATE_HZ as f32, STEREO_CHANNELS, 10_000);
    let mut sum_sq = 0.0_f64;
    let mut sum_l_sq = 0.0_f64;
    let mut sum_r_sq = 0.0_f64;
    let mut sum_lr = 0.0_f64;
    let mut sum_dc = 0.0_f64;
    let mut diff_sq = 0.0_f64;
    let mut peak = 0.0_f32;
    let mut max_step = 0.0_f32;
    let mut prev_l = 0.0_f32;
    let mut prev_r = 0.0_f32;
    let mut frames_total = 0usize;
    for _ in 0..80 {
        let mut out = node.process_buffer(DataBatch::new(Vec::new()), 128, &mut pool, &ctx);
        for val in out.drain_all() {
            if let DataValue::Audio(buf) = val {
                let raw = buf.as_raw();
                for &[l, r] in raw.as_chunks::<STEREO_CHANNELS>().0 {
                    assert!(l.is_finite() && r.is_finite(), "non-finite sample rendered");
                    peak = peak.max(l.abs()).max(r.abs());
                    max_step = max_step.max((l - prev_l).abs()).max((r - prev_r).abs());
                    prev_l = l;
                    prev_r = r;
                    sum_sq += f64::from(l) * f64::from(l) + f64::from(r) * f64::from(r);
                    sum_l_sq += f64::from(l) * f64::from(l);
                    sum_r_sq += f64::from(r) * f64::from(r);
                    sum_lr += f64::from(l) * f64::from(r);
                    sum_dc += f64::from(l) + f64::from(r);
                    let d = f64::from(l - r);
                    diff_sq += d * d;
                    frames_total += 1;
                }
                buf.recycle(&mut pool);
            }
        }
    }
    let rms = libm::sqrt(sum_sq / (frames_total * STEREO_CHANNELS) as f64) as f32;
    let dc = (sum_dc / (frames_total * STEREO_CHANNELS) as f64).abs() as f32;
    let stereo_diff_rms = libm::sqrt(diff_sq / frames_total as f64) as f32;
    let crest = if rms > 0.0 { peak / rms } else { 0.0 };
    let corr_denom = libm::sqrt((sum_l_sq * sum_r_sq).max(1e-12));
    let lr_corr = (sum_lr / corr_denom) as f32;
    assert!(
        rms > 0.02,
        "default patch chord should have healthy audible RMS, got {rms}"
    );
    assert!(
        peak < 0.92,
        "default patch 4-voice chord must stay below -0.7 dBFS headroom, got peak={peak}"
    );
    assert!(
        crest > 2.0,
        "default patch chord should keep musical transient dynamics (crest={crest})"
    );
    assert!(
        max_step < 0.35,
        "excessive sample discontinuity / click detected: max_step={max_step}"
    );
    assert!(dc < 0.015, "excessive DC offset in default patch: {dc}");
    assert!(
        stereo_diff_rms > 5e-4,
        "Ensemble Chorus + Plate Reverb must create genuine stereo width (L-R rms={stereo_diff_rms})"
    );
    assert!(
        (-0.2..0.995).contains(&lr_corr),
        "stereo L/R correlation must be wide yet mono-compatible (got {lr_corr})"
    );

    let mut soft = TonaRackSubgraphNode::new(None);
    soft.activate(DEFAULT_SAMPLE_RATE_HZ, 256);
    soft.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.28,
        },
    });
    let soft_rms = render_rms(&mut soft, 24);
    let mut loud = TonaRackSubgraphNode::new(None);
    loud.activate(DEFAULT_SAMPLE_RATE_HZ, 256);
    loud.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.88,
        },
    });
    let loud_rms = render_rms(&mut loud, 24);
    assert!(
        loud_rms > soft_rms * 1.4,
        "velocity sensitivity must scale dynamics meaningfully (soft={soft_rms}, loud={loud_rms})"
    );

    for midi_note in [48u8, 55, 58, 63] {
        node.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel: 0,
                note: midi_note,
                velocity: 0.0,
            },
        });
    }
    let release_rms = render_rms(&mut node, 280);
    assert!(release_rms.is_finite(), "non-finite release RMS");
    let tail_rms = render_rms(&mut node, 16);
    assert!(
        tail_rms < rms * 0.25,
        "release tail must decay cleanly after NoteOff (sustain={rms}, tail={tail_rms})"
    );
}

#[test]
fn modulation_input_ports_and_offline_lfo_wiring_render_audibly() {
    let patch = sample_synth_filter_patch_json(220.0);
    let src = alloc::format!(
        "bpm: 128\n\
             tonarack_vst3 = Vst3(\"TonaRack.vst3\", patch: '{patch}', cutoff: 1800hz, res: 0.40)\n\
             lfo = Lfo(rate: 4hz, depth: 0.8)\n\
             lfo * 400hz -> tonarack_vst3.cutoff\n\
             #intro 4bars {{\n\
               tonarack_vst3 [C3:4@0.9 Eb3:4@0.9 G3:4@0.9 Bb3:4@0.9]\n\
             }}\n"
    );
    let lens = crate::lens::extract_document_lens(&src);
    let sample_bank: BTreeMap<String, crate::runtime::SampleBuffer> = BTreeMap::new();
    let rendered = crate::ffi_offline_render::render_offline_audio_window(
        &src,
        &lens,
        &sample_bank,
        crate::ffi_offline_render::OfflineRenderDefaults {
            sample_rate: 44_100.0,
            bpm: 128.0,
        },
        crate::ffi_offline_render::OfflineRenderRequest {
            duration_seconds: Some(1.0),
            sample_rate: Some(44_100),
            bit_depth: Some(16),
            ..Default::default()
        },
    );
    assert_eq!(rendered.left.len(), 44_100);
    let peak = rendered
        .left
        .iter()
        .chain(rendered.right.iter())
        .fold(0.0_f32, |acc, &x| acc.max(x.abs()));
    assert!(
        peak > 0.05,
        "LFO-modulated TonaRackSubgraphNode must compile topology and render audibly (peak={peak})"
    );
}

#[test]
fn cutoff_hz_modulation_sweeps_smoothly_across_zero_crossing_with_zero_rt_growth() {
    use audio_engine::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    let patch = sample_synth_filter_patch_json(1_800.0);
    let mut node = TonaRackSubgraphNode::new(Some(&patch));
    node.activate(48_000.0, 128);
    let initial_mod_cap = node.pending_mod_updates.capacity();
    assert!(initial_mod_cap >= node.input_ports.len());

    let cutoff_port_idx = node
        .input_ports
        .iter()
        .position(|p| p.name.eq_ignore_ascii_case("cutoff"))
        .expect("cutoff port must exist");

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48_000.0, 2, 10_000);

    // Block 0: bipolar Hz LFO block oscillating to +320 Hz latches additive-Hz mode even when sample 0 is 0.0.
    let mut mod_buf = pool.get_audio_buffer_zeroed(128, 1);
    mod_buf.as_raw_mut()[0] = 0.0;
    mod_buf.as_raw_mut()[64] = 320.0;
    let mut batch = DataBatch::with_capacity_and_pool(cutoff_port_idx + 1, &mut pool);
    for idx in 0..=cutoff_port_idx {
        if idx == cutoff_port_idx {
            batch.push(DataValue::Audio(mod_buf.clone()));
        } else {
            batch.push(DataValue::Control(0.0));
        }
    }
    mod_buf.recycle(&mut pool);
    let out = node.process_buffer(batch, 128, &mut pool, &ctx);
    out.return_to_pool(&mut pool);
    assert_eq!(
        node.pending_mod_updates.capacity(),
        initial_mod_cap,
        "process_buffer must never reallocate pending_mod_updates on the audio thread"
    );

    // Zero-crossing sweep from -320 Hz through -5 Hz, 0 Hz, +5 Hz, +320 Hz must stay strictly
    // additive around 1,800 Hz (zero jump to 20 Hz or 20 kHz inside [-10, +10]).
    let mut prev = 0.0_f32;
    for (i, delta) in [-320.0_f32, -9.9, -1.0, 0.0, 1.0, 9.9, 320.0]
        .into_iter()
        .enumerate()
    {
        let resolved = node.resolve_relative_mod_value(
            "cutoff",
            super::ModBlockSample {
                value: delta,
                block_peak: delta.abs(),
            },
        );
        let expected = 1_800.0 + delta;
        assert!(
            (resolved - expected).abs() < 1e-3,
            "expected smooth additive cutoff {expected} Hz at delta={delta}, got {resolved}"
        );
        if i > 0 {
            assert!(resolved > prev, "cutoff sweep must be strictly monotonic");
        }
        prev = resolved;
    }
}
