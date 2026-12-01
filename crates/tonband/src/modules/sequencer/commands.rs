use alloc::borrow::Cow;

use serde::{Deserialize, Serialize};

/// `SequencerCommand` enum.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SequencerCommand {
    SetTrackCount(usize),
    SetGlobalLength(usize),
    SetArpMode(usize, crate::data_model::ArpMode),
    GenerateEuclidean(usize),  // track
    MutatePattern(usize, f32), // track, mutation amount (0.0 - 1.0)
    SetPlaybackDirection(usize, crate::data_model::PlaybackDirection), // track, dir
    SetGrooveAmount(f32),
    SetTrackSwing(usize, Option<f32>), // track, swing amount
    SetTrackMute(usize, bool),
    SetTrackSolo(usize, bool),
    SpliceZone(usize, f64),                          // track, beat
    RecordAutomation(usize, Cow<'static, str>, f32), // track, param_name, value
    SetPreviewMode(bool),
    AuditionStep(usize, usize), // track, step
    StopAudition(usize, usize), // track, step
    DumpRetrospectiveMidi,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_command_variants_construction() {
        let commands = [
            SequencerCommand::SetTrackCount(4),
            SequencerCommand::SetGlobalLength(16),
            SequencerCommand::SetGrooveAmount(0.5),
            SequencerCommand::SetTrackMute(0, true),
            SequencerCommand::SetTrackSolo(1, false),
            SequencerCommand::SetPreviewMode(true),
            SequencerCommand::DumpRetrospectiveMidi,
        ];
        // Ensure every variant is constructible and Debug-formats without panicking.
        for cmd in &commands {
            assert_ne!(alloc::format!("{cmd:?}").len(), 0);
        }
    }

    #[test]
    fn test_command_debug_format() {
        let cmd = SequencerCommand::SetTrackCount(8);
        let debug = alloc::format!("{cmd:?}");
        assert!(debug.contains("SetTrackCount"));
        assert!(debug.contains('8'));
    }

    #[test]
    fn test_command_clone() {
        let cmd = SequencerCommand::MutatePattern(0, 0.5);
        let cloned = cmd.clone();
        let debug_original = alloc::format!("{cmd:?}");
        let debug_cloned = alloc::format!("{cloned:?}");
        assert_eq!(debug_original, debug_cloned);
    }

    #[test]
    fn test_command_splice_zone() {
        let cmd = SequencerCommand::SpliceZone(2, 4.5);
        let debug = alloc::format!("{cmd:?}");
        assert!(debug.contains("SpliceZone"));
    }
}
