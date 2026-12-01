//! Audio stability tests: amplitude drift, clicks/artifacts, warmup latency.

use super::*;

#[test]
fn test_all_presets_no_amplitude_drift() {
    let registry = &*REGISTRY;
    let mut failed = Vec::new();

    for &preset in ALL_PRESETS {
        const BLOCKS_PER_SEGMENT: usize = 500;
        const NUM_SEGMENTS: usize = 4;

        audio_engine::buffer_pool::clear_global_pool();
        println!("Testing amplitude stability for preset: {preset:?}");

        let (mut audio_state, rx, state, node_defs) = setup_preset(preset, registry, true, true);

        if node_defs.is_empty() || state.nodes.is_empty() {
            println!("  Skipping preset: {preset:?}");
            continue;
        }

        let mut output = vec![0.0; 1024];
        let mut segment_rms = [0.0f64; NUM_SEGMENTS];

        for segment_rms_val in &mut segment_rms {
            let mut sum_sq = 0.0f64;
            let mut sample_count = 0usize;
            for _ in 0..BLOCKS_PER_SEGMENT {
                audio_state.process(&mut output, None, &rx);
                for &s in &output {
                    sum_sq += f64::from(s) * f64::from(s);
                    sample_count += 1;
                }
            }
            *segment_rms_val = if sample_count > 0 {
                (sum_sq / sample_count as f64).sqrt()
            } else {
                0.0
            };
        }

        drop(audio_state);

        println!(
            "  RMS per segment: [{:.6}, {:.6}, {:.6}, {:.6}]",
            segment_rms[0], segment_rms[1], segment_rms[2], segment_rms[3]
        );

        // Segment 4 RMS should be <10x segment 1 RMS; skip if segment 1 is near-zero.
        let seg1 = segment_rms[0];
        let seg4 = segment_rms[3];
        if seg1 > 1e-6 && seg4 > seg1 * 10.0 {
            println!(
                "  ERROR: Preset {preset:?} shows amplitude drift! seg1={seg1:.6}, seg4={seg4:.6}, ratio={:.1}",
                seg4 / seg1
            );
            failed.push((preset, seg1, seg4));
        }
    }

    assert!(
        failed.is_empty(),
        "The following presets show amplitude drift (unbounded growth): {failed:?}"
    );
}

#[test]
fn test_all_presets_no_clicks_or_artifacts() {
    let registry = &*REGISTRY;
    let mut failed = Vec::new();

    for &preset in ALL_PRESETS {
        audio_engine::buffer_pool::clear_global_pool();
        println!("Testing for clicks/artifacts in preset: {preset:?}");

        let (mut audio_state, rx, state, node_defs) = setup_preset(preset, registry, true, true);

        if node_defs.is_empty() || state.nodes.is_empty() {
            println!("  Skipping preset: {preset:?}");
            continue;
        }

        let mut output = vec![0.0; 1024];
        let mut spike_count = 0usize;
        let mut max_amplitude = 0.0f32;

        // Track last sample per channel from previous block for inter-block checks
        let mut prev_last = [0.0f32; 2];
        let mut prev_mean_deriv = [0.0f32; 2];
        let mut is_first_block = true;

        for _ in 0..500 {
            audio_state.process(&mut output, None, &rx);

            for channel in 0..2 {
                let first_sample = output[channel];
                let mut prev = first_sample;
                let mut block_max = prev.abs();
                let mut deriv_sum = 0.0f64;

                let mut max_intra_deriv = 0.0f32;

                for frame in 1..512 {
                    let sample = output[frame * 2 + channel];
                    let deriv = (sample - prev).abs();
                    deriv_sum += f64::from(deriv);
                    block_max = block_max.max(sample.abs());
                    max_intra_deriv = max_intra_deriv.max(deriv);
                    prev = sample;
                }

                max_amplitude = max_amplitude.max(block_max);
                let mean_deriv = (deriv_sum / 511.0) as f32;
                let last_sample = output[511 * 2 + channel];

                // Check inter-block boundary discontinuity (where real audio glitches manifest).
                if !is_first_block && block_max > 0.01 {
                    let boundary_deriv = (first_sample - prev_last[channel]).abs();
                    // Use the larger of current and previous block's mean derivative
                    // as the baseline for "normal" transitions
                    let baseline = mean_deriv.max(prev_mean_deriv[channel]).max(1e-6);

                    // A boundary discontinuity > 50× the typical derivative
                    // AND > 0.5 absolute AND significantly exceeding intra-block transitions is a suspicious click
                    if boundary_deriv > 0.5
                        && boundary_deriv / baseline > 50.0
                        && boundary_deriv > max_intra_deriv * 1.5
                    {
                        spike_count += 1;
                    }
                }

                prev_last[channel] = last_sample;
                prev_mean_deriv[channel] = mean_deriv;
            }
            is_first_block = false;
        }

        drop(audio_state);

        println!("  Max amplitude: {max_amplitude}, spike_count: {spike_count}");

        // More than 5 inter-block boundary clicks across 500 blocks is suspicious
        if spike_count > 5 {
            println!("  ERROR: Preset {preset:?} has {spike_count} inter-block boundary clicks!");
            failed.push((preset, spike_count));
        }
    }

    assert!(
        failed.is_empty(),
        "The following presets have clicks/artifacts (too many discontinuity spikes): {failed:?}"
    );
}

#[test]
fn test_all_presets_warmup_latency() {
    const MAX_BLOCKS: usize = 600;
    const THRESHOLD: f32 = 1e-5;
    // >260 blocks after warmup (~3 seconds at 512 frames / 44100 Hz ≈ 11.6ms/block)
    const MAX_LATENCY_BLOCKS: usize = 260;

    let registry = &*REGISTRY;
    let mut failed = Vec::new();

    for &preset in ALL_PRESETS {
        audio_engine::buffer_pool::clear_global_pool();
        println!("Testing warmup latency for preset: {preset:?}");

        // setup_preset already does 10 warmup blocks, so block 0 here = block 11 total
        let (mut audio_state, rx, state, node_defs) = setup_preset(preset, registry, true, true);

        if node_defs.is_empty() || state.nodes.is_empty() {
            println!("  Skipping preset: {preset:?}");
            continue;
        }

        let mut output = vec![0.0; 1024];
        let mut first_audio_block: Option<usize> = None;

        for block in 0..MAX_BLOCKS {
            audio_state.process(&mut output, None, &rx);
            let max_amp = output.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
            if max_amp > THRESHOLD {
                first_audio_block = Some(block);
                break;
            }
        }

        drop(audio_state);

        if let Some(block) = first_audio_block {
            let latency_ms = (block as f64) * (512.0 / 44100.0) * 1000.0;
            println!("  First audio at block {block} ({latency_ms:.1}ms after warmup)");
            if block > MAX_LATENCY_BLOCKS {
                println!(
                    "  ERROR: Preset {preset:?} has excessive warmup latency: \
                     block {block} ({latency_ms:.1}ms)"
                );
                failed.push((preset, block, latency_ms));
            }
        } else {
            println!("  No audio detected within {MAX_BLOCKS} blocks");
            // Not a failure here — audio production is tested separately in test 1
        }
    }

    assert!(
        failed.is_empty(),
        "Presets with excessive warmup latency (>{MAX_LATENCY_BLOCKS} blocks): {failed:?}"
    );
}
