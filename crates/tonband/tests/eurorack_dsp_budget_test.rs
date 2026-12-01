//! Per-module DSP microsecond budget audit matching the default `Eurorack Vibes` preset.
//!
//! Measures single-threaded `256`-frame (`5,333 us` at 48 kHz) execution cost of each
//! module configured identically to `eurorack_vibes.json` so mobile/WASM and desktop
//! real-time hotspots are pinpointed directly.

use std::time::Instant;

use tonband::{
    AudioCommand, AudioThreadState,
    commands::RenderWire,
    engine::types::CommandReceiver,
    events::{MidiEvent, TimedMidiEvent},
    graph::{
        AudioBufferPool, DataBatch, DataValue, ExecutionUnit, GraphNode, NodeId, ProcessContext,
    },
    modules::{
        compressor::CompressorNode, drum_machine::DrumMachineNode, ladder_filter::LadderFilterNode,
        limiter::LimiterNode, mixer::MixerNode, mod_effect::ModEffectNode,
        poly_synth::node::PolySynthNode, reverb::ReverbNode, sequencer::SequencerNode,
        wavetable::WavetableNode,
    },
};

const SAMPLE_RATE: f64 = 48_000.0;
const BLOCK_FRAMES: usize = 256;
const CHANNELS: usize = 2;
const WARMUP_ITERS: usize = 40;
const BENCH_ITERS: usize = 400;

struct EmptyRx;
impl CommandReceiver for EmptyRx {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

fn measure_node(name: &str, node: &mut dyn GraphNode, with_audio_in: bool) -> f64 {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE as f32, CHANNELS, 0);
    let def = node.definition();
    let num_inputs = def.inputs.len();
    node.activate(SAMPLE_RATE, BLOCK_FRAMES);

    let mut run_once = |phase: usize| {
        let mut batch = DataBatch::with_capacity_and_pool(num_inputs, &mut pool);
        for port_idx in 0..num_inputs {
            if with_audio_in && port_idx == 0 {
                let mut buf = pool.get_audio_buffer(BLOCK_FRAMES, CHANNELS);
                for (i, s) in buf.as_raw_mut().iter_mut().enumerate() {
                    let t = ((phase * BLOCK_FRAMES + i / CHANNELS) as f32) * 0.015;
                    *s = t.sin() * 0.35;
                }
                batch.push_with_pool(DataValue::Audio(buf), &mut pool);
            } else {
                batch.push_with_pool(DataValue::None, &mut pool);
            }
        }
        let out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        out.return_to_pool(&mut pool);
    };

    for i in 0..WARMUP_ITERS {
        run_once(i);
    }
    let t0 = Instant::now();
    for i in 0..BENCH_ITERS {
        run_once(WARMUP_ITERS + i);
    }
    let us = t0.elapsed().as_secs_f64() * 1_000_000.0 / (BENCH_ITERS as f64);
    println!("  {name:34} : {us:7.1} us / 256 frames");
    us
}

#[test]
fn test_eurorack_vibes_per_module_dsp_microseconds() {
    println!("=== Eurorack Vibes per-module DSP cost @ 48 kHz / 256 frames (budget = 5333 us) ===");

    let mut total_us = 0.0;

    // 1. PolySynth (4 active voices, unison=0.65, osc_mix=0.5, cutoff=15k, SvfLp)
    let mut poly = PolySynthNode::new(16);
    poly.set_parameter("unison", DataValue::Control(0.65));
    poly.set_parameter("osc_mix", DataValue::Control(0.5));
    poly.set_parameter("cutoff", DataValue::Control(15_000.0));
    poly.set_parameter("resonance", DataValue::Control(0.25));
    poly.set_parameter("release", DataValue::Control(0.75));
    for note in [48u8, 55, 60, 64] {
        poly.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.85,
            },
        });
    }
    total_us += measure_node("PolySynth (4v, unison=0.65)", &mut poly, false);

    // 1b. PolySynth (8 active voices — e.g. sustained chord + release tail!)
    let mut poly8 = PolySynthNode::new(16);
    poly8.set_parameter("unison", DataValue::Control(0.65));
    poly8.set_parameter("osc_mix", DataValue::Control(0.5));
    poly8.set_parameter("cutoff", DataValue::Control(15_000.0));
    poly8.set_parameter("resonance", DataValue::Control(0.25));
    poly8.set_parameter("release", DataValue::Control(0.75));
    for note in [48u8, 52, 55, 59, 60, 64, 67, 71] {
        poly8.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.85,
            },
        });
    }
    let poly8_us = measure_node("PolySynth (8v, unison=0.65)", &mut poly8, false);
    assert!(
        poly8_us < 1_000.0,
        "PolySynth 8-voice cost ({poly8_us:.1} us) exceeded 1 ms budget"
    );

    // 2. Wavetable (unison=3, oversample=1.0, morph=0.85)
    let mut wt = WavetableNode::default();
    wt.set_parameter("unison", DataValue::Control(3.0));
    wt.set_parameter("oversample", DataValue::Control(1.0));
    wt.set_parameter("morph", DataValue::Control(0.85));
    wt.set_parameter("detune", DataValue::Control(0.18));
    wt.set_parameter("spread", DataValue::Control(0.65));
    total_us += measure_node("Wavetable (unison=3, os=true)", &mut wt, false);

    // 3. LadderFilter (oversample=1.0, drive=1.6, res=0.35)
    let mut ladder = LadderFilterNode::default();
    ladder.set_parameter("oversample", DataValue::Control(1.0));
    ladder.set_parameter("drive", DataValue::Control(1.6));
    ladder.set_parameter("resonance", DataValue::Control(0.35));
    ladder.set_parameter("cutoff", DataValue::Control(12_000.0));
    total_us += measure_node("LadderFilter (os=true, drive=1.6)", &mut ladder, true);

    // 4. Reverb (shimmer=0.35, decay=0.85, mod_depth=1.0, mix=0.32)
    let mut rev = ReverbNode::default();
    rev.set_parameter("shimmer", DataValue::Control(0.35));
    rev.set_parameter("decay", DataValue::Control(0.85));
    rev.set_parameter("mod_depth", DataValue::Control(1.0));
    rev.set_parameter("mod_rate", DataValue::Control(0.65));
    rev.set_parameter("mix", DataValue::Control(0.32));
    total_us += measure_node("Reverb (shimmer=0.35, decay=0.85)", &mut rev, true);

    // 5. Limiter (oversample=1.0, lookahead_ms=5.0)
    let mut lim = LimiterNode::default();
    lim.set_parameter("oversample", DataValue::Control(1.0));
    lim.set_parameter("lookahead_ms", DataValue::Control(5.0));
    lim.set_parameter("ceiling", DataValue::Control(-1.5));
    total_us += measure_node("Limiter (os=1.0, lookahead=5ms)", &mut lim, true);

    // 6. Compressor (lookahead_ms=3.0)
    let mut comp = CompressorNode::default();
    comp.set_parameter("lookahead_ms", DataValue::Control(3.0));
    comp.set_parameter("threshold_db", DataValue::Control(-22.0));
    comp.set_parameter("ratio", DataValue::Control(4.0));
    total_us += measure_node("Compressor (lookahead=3ms)", &mut comp, true);

    // 7. DrumMachine (3 active hits)
    let mut drums = DrumMachineNode::default();
    for note in [36u8, 38, 42] {
        drums.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.9,
            },
        });
    }
    total_us += measure_node("DrumMachine (kick+snare+hat)", &mut drums, false);

    // 8. ModEffect
    let mut mod_fx = ModEffectNode::default();
    mod_fx.set_parameter("depth", DataValue::Control(0.7));
    mod_fx.set_parameter("rate", DataValue::Control(1.2));
    mod_fx.set_parameter("mix", DataValue::Control(0.5));
    total_us += measure_node("ModEffect (chorus/flanger)", &mut mod_fx, true);

    // 9. Mixer (18 channels)
    let mut mixer = MixerNode::default();
    total_us += measure_node("Mixer (18ch)", &mut mixer, true);

    // 10. Sequencer
    let mut seq = SequencerNode::default();
    total_us += measure_node("Sequencer", &mut seq, false);

    // 11. Compare AudioThreadState parallel=true vs parallel=false on a 6-node graph!
    for &parallel in &[false, true] {
        let mut st = AudioThreadState::new(CHANNELS, SAMPLE_RATE);
        st.parallel_enabled = parallel;
        let ids: Vec<NodeId> = (0..6).map(|_| NodeId::new()).collect();
        let mut defs = Vec::new();
        let nodes: Vec<Box<dyn GraphNode>> = vec![
            Box::new(PolySynthNode::new(16)),
            Box::new(WavetableNode::default()),
            Box::new(LadderFilterNode::default()),
            Box::new(ReverbNode::default()),
            Box::new(CompressorNode::default()),
            Box::new(LimiterNode::default()),
        ];
        for (id, node) in ids.iter().copied().zip(nodes) {
            defs.push((id, node.definition()));
            st.handle_command(AudioCommand::SpawnNode(id, node));
        }
        st.handle_command(AudioCommand::SetMasterOutput(Some(ids[5])));
        st.handle_command(AudioCommand::UpdateTopology {
            wires: vec![
                RenderWire {
                    source: ids[0],
                    source_port: 0,
                    target: ids[3],
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: ids[1],
                    source_port: 0,
                    target: ids[2],
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: ids[3],
                    source_port: 0,
                    target: ids[4],
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: ids[4],
                    source_port: 0,
                    target: ids[5],
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(ids[0]), ExecutionUnit::Node(ids[1])],
                vec![ExecutionUnit::Node(ids[2]), ExecutionUnit::Node(ids[3])],
                vec![ExecutionUnit::Node(ids[4])],
                vec![ExecutionUnit::Node(ids[5])],
            ],
            definitions: defs,
            modulations: Vec::new(),
        });
        st.handle_command(AudioCommand::SetTransportPlaying(true));
        let mut out = vec![0.0f32; BLOCK_FRAMES * CHANNELS];
        let rx = EmptyRx;
        for _ in 0..20 {
            st.process(&mut out, None, &rx);
        }
        let t0 = Instant::now();
        for _ in 0..200 {
            st.process(&mut out, None, &rx);
        }
        let graph_us = t0.elapsed().as_secs_f64() * 1_000_000.0 / 200.0;
        println!(
            "  AudioThreadState 6-node (parallel={parallel:5}) : {graph_us:7.1} us / 256 frames"
        );
    }

    println!("  SUM of individual Eurorack modules     : {total_us:7.1} us / 256 frames");
    assert!(
        total_us < 5_333.0,
        "Eurorack modules exceeded 48 kHz / 256-frame real-time budget ({total_us:.1} us)"
    );
}
