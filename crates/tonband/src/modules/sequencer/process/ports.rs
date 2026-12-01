use alloc::{format, string::String, vec::Vec};

use fast_rands::Rand;

use crate::{
    data_model::PlaybackDirection,
    graph::{DataType, PortDefinition},
    modules::sequencer::node::SequencerNode,
};

impl SequencerNode {
    pub(crate) fn get_current_pattern_len(
        &self,
        track_idx: usize,
        length_override: Option<usize>,
    ) -> usize {
        if let Some(l) = length_override {
            return l;
        }
        self.sequence_data
            .tracks
            .get(track_idx)
            .and_then(|t| t.patterns.get(self.current_pattern_index))
            .map_or(self.default_steps, |p| p.length)
    }

    pub(crate) fn calculate_base_step(
        rng: &mut fast_rands::StdRand,
        per_track_step: &[usize],
        track_idx: usize,
        effective_abs_step: i64,
        mods: (i64, i64),
        playback_direction: PlaybackDirection,
        pattern_info: (usize, i32),
    ) -> i64 {
        let (dir_mod, offset_mod) = mods;
        let (pattern_len, pattern_offset) = pattern_info;
        match playback_direction {
            PlaybackDirection::Forward => effective_abs_step * dir_mod + offset_mod,
            PlaybackDirection::Backward => {
                pattern_len as i64 - 1 - (effective_abs_step * dir_mod + offset_mod)
            }
            PlaybackDirection::PingPong => {
                let cycle = (pattern_len * 2).saturating_sub(2).max(1) as i64;
                let s_in_cycle = (effective_abs_step * dir_mod + offset_mod).rem_euclid(cycle);
                if s_in_cycle < pattern_len as i64 {
                    s_in_cycle
                } else {
                    cycle - s_in_cycle
                }
            }
            PlaybackDirection::Random => (rng.next() % pattern_len as u64).cast_signed(),
            PlaybackDirection::Drunk => {
                let step_diff = (rng.next() % 2).cast_signed() * 2 - 1; // +1 or -1
                let prev_s = per_track_step[track_idx] as i64;
                prev_s + step_diff - offset_mod - i64::from(pattern_offset)
            }
        }
    }

    pub(crate) fn add_custom_ports(&self, def: &mut crate::graph::NodeDefinition) {
        self.add_pattern_override_ports(&mut def.inputs);
        Self::add_legacy_ports(&mut def.outputs);
        self.add_dynamic_automation_ports(&mut def.outputs);
    }

    pub(crate) fn add_pattern_override_ports(&self, inputs: &mut Vec<PortDefinition>) {
        for i in 0..self.track_count {
            inputs.push(PortDefinition::new(
                format!("pattern_in_{i}"),
                vec![DataType::Audio, DataType::Control],
                crate::graph::PortType::Optional,
                format!("Pattern Override for Track {i}"),
            ));
        }
    }

    pub(crate) fn add_legacy_ports(outputs: &mut Vec<PortDefinition>) {
        for i in 0..8 {
            outputs.push(PortDefinition::new(
                format!("midi_drums_{i}"),
                vec![DataType::Midi],
                crate::graph::PortType::Optional,
                format!("Legacy alias for midi_out_{i}"),
            ));
        }

        for i in 0..8 {
            outputs.push(PortDefinition::new(
                format!("midi_synth_{i}"),
                vec![DataType::Midi],
                crate::graph::PortType::Optional,
                format!("Legacy alias for midi_out_{}", i + 8),
            ));
        }

        outputs.push(PortDefinition::new(
            String::from("events"),
            vec![DataType::Midi],
            crate::graph::PortType::Optional,
            "Alias for midi_out_0 (Legacy)",
        ));

        outputs.push(PortDefinition::new(
            String::from("midi_synth_8"),
            vec![DataType::Midi],
            crate::graph::PortType::Optional,
            "Legacy expansion port",
        ));
    }

    pub(crate) fn add_dynamic_automation_ports(&self, outputs: &mut Vec<PortDefinition>) {
        for target in self.collect_unique_automation_targets() {
            let doc = format!("Automation output for {target}");
            outputs.push(PortDefinition::new(
                target,
                vec![DataType::Control],
                crate::graph::PortType::Optional,
                doc,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_calculate_base_step_forward() {
        let mut rng = fast_rands::StdRand::default();
        let per_track_step = [0usize; 16];
        let result = SequencerNode::calculate_base_step(
            &mut rng,
            &per_track_step,
            0,
            4_i64,
            (1_i64, 0_i64),
            PlaybackDirection::Forward,
            (16_usize, 0_i32),
        );
        assert_eq!(result, 4);
    }

    #[test]
    fn test_calculate_base_step_backward() {
        let mut rng = fast_rands::StdRand::default();
        let per_track_step = [0usize; 16];
        let result = SequencerNode::calculate_base_step(
            &mut rng,
            &per_track_step,
            0,
            3_i64,
            (1_i64, 0_i64),
            PlaybackDirection::Backward,
            (16_usize, 0_i32),
        );
        // backward: pattern_len - 1 - step = 16 - 1 - 3 = 12
        assert_eq!(result, 12);
    }

    #[test]
    fn test_calculate_base_step_pingpong() {
        let mut rng = fast_rands::StdRand::default();
        let per_track_step = [0usize; 16];
        let result = SequencerNode::calculate_base_step(
            &mut rng,
            &per_track_step,
            0,
            20_i64,
            (1_i64, 0_i64),
            PlaybackDirection::PingPong,
            (16_usize, 0_i32),
        );
        assert_eq!(result, 10);
    }

    #[test]
    fn test_calculate_base_step_random_in_range() {
        let mut rng = fast_rands::StdRand::default();
        let per_track_step = [0usize; 16];
        let result = SequencerNode::calculate_base_step(
            &mut rng,
            &per_track_step,
            0,
            0_i64,
            (1_i64, 0_i64),
            PlaybackDirection::Random,
            (16_usize, 0_i32),
        );
        assert!((0..16).contains(&result));
    }

    #[test]
    fn test_add_legacy_ports_count() {
        let mut outputs = Vec::new();
        SequencerNode::add_legacy_ports(&mut outputs);
        // 8 drum aliases + 8 synth aliases + "events" + "midi_synth_8" = 18
        assert_eq!(outputs.len(), 18);
    }
}
