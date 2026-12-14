mod midi_dispatch;
pub mod node;
pub mod patch;
pub mod state;
pub mod voice;
pub mod voices;

pub use node::PolySynthNode;
pub use patch::PolySynthPatch;
pub use state::PolySynthState;
pub use voice::{PolyVoice, Voice};
pub use voices::{LoadingVoice, OscillatorVoice, PolySynthFilterType, SampleVoice};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_model::NodeState;

    #[test]
    fn test_poly_synth_reexports_accessible() {
        // Verify key re-exports resolve at compile time with expected defaults
        let patch = PolySynthPatch::Sine;
        assert!(matches!(patch, PolySynthPatch::Sine));
        let state = PolySynthState::default();
        assert_eq!(state.module_name(), "Poly Synth");
    }

    #[test]
    fn test_oscillator_voice_from_reexport() {
        let voice = OscillatorVoice::new(PolySynthPatch::Saw, 440.0, 1.0, 44100.0);
        // Verify voice was created (it's a valid object, not a zero-size stub)
        assert!(std::mem::size_of_val(&voice) > 0);
    }

    #[test]
    fn test_poly_synth_lfo_does_not_decay_base_cutoff() {
        use crate::{
            events::{MidiEvent, TimedMidiEvent},
            graph::{AudioBufferPool, DataBatch, GraphNode, ProcessContext},
        };

        let mut node = PolySynthNode::new(8);
        node.activate_impl(48000.0, 128);
        node.cutoff = 3900.0;
        node.lfo_rate = 5.2;
        node.lfo_depth = 0.20;
        node.waveform = PolySynthPatch::Sax as u8 as f32;

        node.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 69,
                velocity: 0.9,
            },
        });

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(48000.0, 2, 100_000);

        let mut late_peak = 0.0_f32;
        for block_idx in 0..500 {
            let mut outputs = node.process_buffer(DataBatch::default(), 128, &mut pool, &ctx);
            if block_idx >= 400
                && let Some(crate::graph::DataValue::Audio(buf)) = outputs.first()
            {
                for &s in buf.as_raw() {
                    late_peak = late_peak.max(s.abs());
                }
            }
            outputs.clear(&mut pool);
        }

        assert!(
            (node.cutoff - 3900.0).abs() < 1e-3,
            "Unmodulated base cutoff must not decay across LFO cycles, got {}",
            node.cutoff
        );
        assert!(
            node.state.cutoff > 2500.0 && node.state.cutoff < 5300.0,
            "LFO-modulated state cutoff should oscillate around 3900 Hz, got {}",
            node.state.cutoff
        );
        assert!(
            late_peak > 0.05,
            "Sustained Sax voice with LFO must remain audible after >1s, got peak {late_peak}"
        );
    }
}
