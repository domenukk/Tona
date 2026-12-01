//! Game audio callback example using `tonband::prelude::*`.
//!
//! Simulates a 60 FPS game loop driving an interleaved stereo hardware callback with a
//! pre-allocated buffer via [`EmbeddedModularGraph::render_interleaved_into`], triggering
//! polyphonic SFX bursts, chord pad swells, pitch-bend sweeps, and continuous O(1) filter
//! modulation with zero steady-state allocations on the render path.

use tonband::prelude::*;

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const STEREO_CHANNELS: usize = 2;
const CALLBACK_FRAMES: usize = 256;
const CALLBACK_SAMPLES: usize = CALLBACK_FRAMES * STEREO_CHANNELS;
const BLOCKS_PER_GAME_TICK: usize = 3; // 3 * 256 = 768 frames (~62.5 Hz tick rate)
const GAME_TICKS: usize = 60;

const NODE_PAD: u32 = 1;
const NODE_PAD_FILTER: u32 = 2;
const NODE_SFX: u32 = 3;
const NODE_MIXER: u32 = 4;
const NODE_REVERB: u32 = 5;
const NODE_MASTER: u32 = 6;

const MIDI_CHANNEL: u8 = 0;
const PAD_CHORD: [u8; 4] = [48, 55, 63, 70];
const SFX_ARPEGGIO: [u8; 4] = [72, 75, 79, 84];
const PAD_VELOCITY: f32 = 0.72;
const SFX_VELOCITY: f32 = 0.88;
const SFX_TICK_STRIDE: usize = 10;
const SFX_GATE_TICKS: usize = 4;
const PAD_BASE_CUTOFF_HZ: f32 = 500.0;
const PAD_MAX_EXTRA_CUTOFF_HZ: f32 = 2_800.0;
const REVERB_MIX: f32 = 0.20;

struct GameAudioHandles {
    graph: EmbeddedModularGraph,
    pad_cutoff_idx: u32,
}

fn setup_game_audio_graph() -> Result<GameAudioHandles, Box<dyn std::error::Error>> {
    let mut graph = EmbeddedModularGraph::new(SAMPLE_RATE_HZ);
    // Build the master bus chain (Mixer -> Reverb -> MasterBus) in one step, then route stems.
    graph.chain(&[
        (NODE_MIXER, "Mixer"),
        (NODE_REVERB, "Reverb"),
        (NODE_MASTER, "MasterBus"),
    ])?;
    graph.spawn_node(NODE_PAD, "PolySynth")?;
    graph.spawn_node(NODE_PAD_FILTER, "ZdfFilter")?;
    graph.spawn_node(NODE_SFX, "PolySynth")?;

    graph.connect_nodes(NODE_PAD, "out", NODE_PAD_FILTER, "in")?;
    graph.connect_nodes(NODE_PAD_FILTER, "out", NODE_MIXER, "in0")?;
    graph.connect_nodes(NODE_SFX, "out", NODE_MIXER, "in1")?;
    assert!(graph.set_node_parameter(NODE_REVERB, "mix", REVERB_MIX));

    let pad_cutoff_idx = graph
        .param_index(NODE_PAD_FILTER, "cutoff")
        .expect("expected ZdfFilter cutoff parameter index");

    for note in PAD_CHORD {
        assert!(graph.note_on(NODE_PAD, MIDI_CHANNEL, note, PAD_VELOCITY, 0));
    }

    Ok(GameAudioHandles {
        graph,
        pad_cutoff_idx,
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut handles = setup_game_audio_graph()?;
    let mut callback_interleaved = [0.0_f32; CALLBACK_SAMPLES];

    let mut active_sfx_note: Option<(u8, usize)> = None;
    let mut max_rms = 0.0_f32;
    let mut max_voices = 0_u32;

    for tick in 0..GAME_TICKS {
        let player_speed = ((tick as f32) / (GAME_TICKS as f32) * core::f32::consts::TAU)
            .sin()
            .mul_add(0.5, 0.5);
        let cutoff_hz = player_speed.mul_add(PAD_MAX_EXTRA_CUTOFF_HZ, PAD_BASE_CUTOFF_HZ);
        assert!(handles.graph.set_node_parameter_fast(
            NODE_PAD_FILTER,
            handles.pad_cutoff_idx,
            cutoff_hz,
        ));

        let bend = ((tick as f32) * 0.2).sin() * 0.15;
        assert!(handles.graph.pitch_bend(NODE_SFX, MIDI_CHANNEL, bend, 0));

        if let Some((held_note, release_tick)) = active_sfx_note
            && tick >= release_tick
        {
            assert!(handles.graph.note_off(NODE_SFX, MIDI_CHANNEL, held_note, 0));
            active_sfx_note = None;
        }

        if tick % SFX_TICK_STRIDE == 0 {
            let step = (tick / SFX_TICK_STRIDE) % SFX_ARPEGGIO.len();
            let sfx_note = SFX_ARPEGGIO[step];
            assert!(
                handles
                    .graph
                    .note_on(NODE_SFX, MIDI_CHANNEL, sfx_note, SFX_VELOCITY, 32)
            );
            active_sfx_note = Some((sfx_note, tick + SFX_GATE_TICKS));
        }

        for _ in 0..BLOCKS_PER_GAME_TICK {
            let frames = handles
                .graph
                .render_interleaved_into(&mut callback_interleaved);
            assert_eq!(frames, CALLBACK_FRAMES);
            assert!(callback_interleaved.iter().all(|s| s.is_finite()));
            max_rms = max_rms.max(handles.graph.rms_level());
            max_voices = max_voices.max(handles.graph.active_voice_count());
        }
    }

    assert!(handles.graph.all_notes_off(NODE_PAD));
    assert!(handles.graph.all_notes_off(NODE_SFX));
    assert!(
        max_rms > 0.01 && max_voices >= PAD_CHORD.len() as u32,
        "expected audible polyphonic game audio (max_rms={max_rms}, max_voices={max_voices})"
    );
    println!(
        "Simulated {GAME_TICKS} game ticks ({} audio callbacks, {} modules available, peak voices {max_voices}, max RMS {max_rms:.4})",
        GAME_TICKS * BLOCKS_PER_GAME_TICK,
        EmbeddedModularGraph::available_modules().len(),
    );
    Ok(())
}
