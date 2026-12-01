#[cfg(test)]
#[expect(
    clippy::module_inception,
    reason = "unit tests conventionally live in a `tests` submodule of the module under test"
)]
mod tests {
    use alloc::vec::Vec;

    use fast_rands::StdRand;

    use crate::{
        data_model::PlaybackDirection,
        events::{MidiEvent, TimedMidiEvent},
        modules::sequencer::node::SequencerNode,
    };

    const DEFAULT_PATTERN_LEN: usize = 32;
    const PATTERN_OFFSET_ZERO: i32 = 0;

    /// Helper to create a `SequencerNode` with reduced track count for lighter tests.
    fn make_test_node(track_count: usize) -> SequencerNode {
        let mut node = SequencerNode::new();
        node.track_count = track_count;
        node.sequence_data.resize_tracks(track_count);
        node.per_track_step.resize(track_count, 0);
        node.per_track_ping_pong_rev.resize(track_count, false);
        node.per_track_step_offset.resize(track_count, 0);
        node.per_track_step_direction.resize(track_count, 1);
        node.engine.track_cycle_count.resize(track_count, 0);
        node
    }

    // --- calculate_base_step tests ---

    #[test]
    fn test_calculate_base_step_forward() {
        let mut rng = StdRand::new();
        let per_track_step = vec![0usize; 4];
        let result = SequencerNode::calculate_base_step(
            &mut rng,
            &per_track_step,
            0,
            5,      // effective_abs_step
            (1, 0), // dir_mod=1, offset_mod=0
            PlaybackDirection::Forward,
            (DEFAULT_PATTERN_LEN, PATTERN_OFFSET_ZERO),
        );
        assert_eq!(result, 5);
    }

    #[test]
    fn test_calculate_base_step_forward_with_direction_modifier() {
        let mut rng = StdRand::new();
        let per_track_step = vec![0usize; 4];
        // dir_mod=-1 means reversed via direction modifier
        let result = SequencerNode::calculate_base_step(
            &mut rng,
            &per_track_step,
            0,
            5,
            (-1, 10), // dir_mod=-1, offset_mod=10
            PlaybackDirection::Forward,
            (DEFAULT_PATTERN_LEN, PATTERN_OFFSET_ZERO),
        );
        // Forward: effective_abs_step * dir_mod + offset_mod = 5 * -1 + 10 = 5
        assert_eq!(result, 5);
    }

    #[test]
    fn test_calculate_base_step_backward() {
        let mut rng = StdRand::new();
        let per_track_step = vec![0usize; 4];
        let pattern_len = 16;
        let result = SequencerNode::calculate_base_step(
            &mut rng,
            &per_track_step,
            0,
            3, // effective_abs_step
            (1, 0),
            PlaybackDirection::Backward,
            (pattern_len, PATTERN_OFFSET_ZERO),
        );
        // Backward: pattern_len - 1 - (effective_abs_step * dir_mod + offset_mod) = 16 - 1 - 3 = 12
        assert_eq!(result, 12);
    }

    #[test]
    fn test_calculate_base_step_backward_at_start() {
        let mut rng = StdRand::new();
        let per_track_step = vec![0usize; 4];
        let pattern_len = 8;
        let result = SequencerNode::calculate_base_step(
            &mut rng,
            &per_track_step,
            0,
            0,
            (1, 0),
            PlaybackDirection::Backward,
            (pattern_len, PATTERN_OFFSET_ZERO),
        );
        // Should be last step: 8 - 1 - 0 = 7
        assert_eq!(result, 7);
    }

    #[test]
    fn test_calculate_base_step_pingpong() {
        let mut rng = StdRand::new();
        let per_track_step = vec![0usize; 4];
        let pattern_len = 4;
        // PingPong cycle length = (4*2)-2 = 6
        // Steps: 0,1,2,3,2,1, 0,1,2,3,2,1, ...

        let mut results = Vec::new();
        for step in 0..8 {
            let result = SequencerNode::calculate_base_step(
                &mut rng,
                &per_track_step,
                0,
                step,
                (1, 0),
                PlaybackDirection::PingPong,
                (pattern_len, PATTERN_OFFSET_ZERO),
            );
            results.push(result);
        }
        // Expected: 0,1,2,3,2,1, 0,1
        assert_eq!(results, vec![0, 1, 2, 3, 2, 1, 0, 1]);
    }

    #[test]
    fn test_calculate_base_step_pingpong_single_step_pattern() {
        let mut rng = StdRand::new();
        let per_track_step = vec![0usize; 4];
        // Pattern length = 1, so cycle = max(1, (2*1)-2) = max(1, 0) = 1
        let result = SequencerNode::calculate_base_step(
            &mut rng,
            &per_track_step,
            0,
            0,
            (1, 0),
            PlaybackDirection::PingPong,
            (1, PATTERN_OFFSET_ZERO),
        );
        assert_eq!(result, 0);
    }

    #[test]
    fn test_calculate_base_step_random_within_bounds() {
        let mut rng = StdRand::new();
        let per_track_step = vec![0usize; 4];
        let pattern_len = 16;

        for _ in 0..100 {
            let result = SequencerNode::calculate_base_step(
                &mut rng,
                &per_track_step,
                0,
                0,
                (1, 0),
                PlaybackDirection::Random,
                (pattern_len, PATTERN_OFFSET_ZERO),
            );
            assert!(
                result >= 0 && result < pattern_len as i64,
                "Random step {result} should be in [0, {pattern_len})"
            );
        }
    }

    #[test]
    fn test_calculate_base_step_drunk_walks_from_previous() {
        let per_track_step = vec![8usize; 4];
        let mut rng = StdRand::new();
        let pattern_len = 16;

        let result = SequencerNode::calculate_base_step(
            &mut rng,
            &per_track_step,
            0,
            0,
            (1, 0),
            PlaybackDirection::Drunk,
            (pattern_len, PATTERN_OFFSET_ZERO),
        );
        // Drunk: prev_s + step_diff - offset_mod - pattern_offset
        // prev_s = 8, step_diff = +1 or -1, offset_mod = 0, pattern_offset = 0
        // result should be 7 or 9
        assert!(
            result == 7 || result == 9,
            "Drunk step {result} should be 7 or 9 from previous step 8"
        );
    }

    // --- get_current_pattern_len tests ---

    #[test]
    fn test_get_current_pattern_len_default() {
        let node = make_test_node(2);
        let len = node.get_current_pattern_len(0, None);
        assert_eq!(len, DEFAULT_PATTERN_LEN);
    }

    #[test]
    fn test_get_current_pattern_len_with_override() {
        let node = make_test_node(2);
        let override_len = 64;
        let len = node.get_current_pattern_len(0, Some(override_len));
        assert_eq!(len, override_len);
    }

    #[test]
    fn test_get_current_pattern_len_custom_pattern_length() {
        let mut node = make_test_node(2);
        node.sequence_data.tracks[0].patterns[0].length = 48;
        let len = node.get_current_pattern_len(0, None);
        assert_eq!(len, 48);
    }

    #[test]
    fn test_get_current_pattern_len_out_of_bounds_track() {
        let node = make_test_node(2);
        // Track 99 doesn't exist, should return default_steps
        let len = node.get_current_pattern_len(99, None);
        assert_eq!(len, DEFAULT_PATTERN_LEN);
    }

    // --- handle_playback_stop tests ---

    #[test]
    fn test_handle_playback_stop_resets_state() {
        let mut node = make_test_node(4);
        // Simulate some playback state
        node.current_step = 15;
        node.per_track_step.fill(7);
        node.per_track_ping_pong_rev.fill(true);
        node.per_track_step_offset.fill(42);
        node.per_track_step_direction.fill(-1);
        node.clock.last_processed_sample = Some(10000);
        node.clock.last_processed_step = Some(7);

        let mut per_track_events: Vec<Vec<TimedMidiEvent>> = vec![vec![]; 4];

        node.handle_playback_stop(&mut per_track_events);

        assert_eq!(
            node.current_step,
            usize::MAX,
            "Step should be reset to MAX sentinel"
        );
        assert!(
            node.per_track_step.iter().all(|&s| s == 0),
            "All per-track steps should be 0"
        );
        assert!(
            node.per_track_ping_pong_rev.iter().all(|&r| !r),
            "All ping-pong reverse flags should be false"
        );
        assert!(node.per_track_step_offset.iter().all(|&o| o == 0));
        assert!(node.per_track_step_direction.iter().all(|&d| d == 1));
        assert!(node.clock.last_processed_sample.is_none());
        assert!(
            node.clock.last_processed_step.is_none(),
            "last_processed_step should be reset on stop"
        );
    }

    #[test]
    fn test_handle_playback_stop_flushes_active_notes() {
        let mut node = make_test_node(2);
        // Add an active note to the engine
        node.engine
            .active_notes
            .push(crate::modules::sequencer::engine::PendingNote {
                channel: 1,
                note: 60,
                remaining_samples: 1000.0,
                total_samples: 2000.0,
                port_index: 0,
                target_bend: 0.0,
                target_pressure: 0.0,
                target_timbre: 0.0,
            });

        let mut per_track_events: Vec<Vec<TimedMidiEvent>> = vec![vec![]; 2];

        node.handle_playback_stop(&mut per_track_events);

        // Active notes should be flushed
        assert_eq!(node.engine.active_notes.len(), 0);
        // NoteOff event should be emitted
        assert_eq!(per_track_events[0].len(), 1);
        match per_track_events[0][0].event {
            MidiEvent::NoteOff { note, .. } => assert_eq!(note, 60),
            _ => panic!("Expected NoteOff event"),
        }
    }

    // --- add_legacy_ports tests ---

    #[test]
    fn test_add_legacy_ports_creates_correct_port_count() {
        let mut outputs = Vec::new();
        SequencerNode::add_legacy_ports(&mut outputs);
        // 8 drum + 8 synth + 1 events + 1 expansion = 18
        assert_eq!(outputs.len(), 18);
    }

    // --- add_dynamic_automation_ports tests ---

    #[test]
    fn test_add_dynamic_automation_ports_empty_when_no_automation() {
        let node = make_test_node(2);
        let mut outputs = Vec::new();
        node.add_dynamic_automation_ports(&mut outputs);
        assert_eq!(outputs.len(), 0);
    }

    #[test]
    fn test_add_dynamic_automation_ports_deduplicates_targets() {
        let mut node = make_test_node(2);
        // Add the same automation target to multiple tracks
        let lane = crate::data_model::AutomationLane::default();
        node.sequence_data.tracks[0].patterns[0]
            .automation_lanes
            .push(("cutoff".into(), lane.clone()));
        node.sequence_data.tracks[1].patterns[0]
            .automation_lanes
            .push(("cutoff".into(), lane));

        let mut outputs = Vec::new();
        node.add_dynamic_automation_ports(&mut outputs);
        // Should only create one port for "cutoff", not duplicated
        assert_eq!(outputs.len(), 1);
    }

    #[test]
    fn test_add_dynamic_automation_ports_multiple_unique_targets() {
        let mut node = make_test_node(2);
        let lane = crate::data_model::AutomationLane::default();
        node.sequence_data.tracks[0].patterns[0]
            .automation_lanes
            .push(("cutoff".into(), lane.clone()));
        node.sequence_data.tracks[0].patterns[0]
            .automation_lanes
            .push(("resonance".into(), lane));

        let mut outputs = Vec::new();
        node.add_dynamic_automation_ports(&mut outputs);
        assert_eq!(outputs.len(), 2);
    }
}
