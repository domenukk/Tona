//! Basic audio quality tests: production, silence, NaN/infinity, stereo balance.

use super::*;

#[test]
fn test_all_presets_produce_audio_when_playing() {
    let registry = &*REGISTRY;
    let mut failed = Vec::new();

    for &preset in ALL_PRESETS {
        audio_engine::buffer_pool::clear_global_pool();
        println!("Testing audio production for preset: {preset:?}");

        let (mut audio_state, rx, state, node_defs) = setup_preset(preset, registry, true, true);

        if node_defs.is_empty() {
            println!("  Skipping preset (no nodes spawned): {preset:?}");
            continue;
        }

        if state.nodes.is_empty() {
            println!("  Skipping state-only preset: {preset:?}");
            continue;
        }

        let mut output = vec![0.0; 1024];
        let mut max_abs = 0.0f32;
        for _ in 0..500 {
            audio_state.process(&mut output, None, &rx);
            for &s in &output {
                max_abs = max_abs.max(s.abs());
            }
        }

        drop(audio_state);
        println!("  Max amplitude: {max_abs}");
        if max_abs <= 0.0 {
            println!("  ERROR: Preset {preset:?} produced no audio!");
            failed.push(preset);
        }
    }

    assert!(
        failed.is_empty(),
        "The following presets produced no audio when playing: {failed:?}"
    );
}

#[test]
fn test_non_autonomous_presets_silent_when_not_playing() {
    let registry = &*REGISTRY;
    let mut failed = Vec::new();

    for &preset in ALL_PRESETS {
        audio_engine::buffer_pool::clear_global_pool();

        // Build state to check for autonomous modules
        let check_state = preset.build_state(registry);
        if check_state.nodes.is_empty() {
            continue;
        }

        // Skip autonomous presets (those that produce sound without MIDI/playing)
        if is_autonomous_preset(preset) || has_autonomous_modules(&check_state) {
            println!("Skipping autonomous preset for silence check: {preset:?}");
            continue;
        }

        println!("Testing silence for preset: {preset:?}");

        let (mut audio_state, rx, state, node_defs) = setup_preset(preset, registry, false, false);

        if node_defs.is_empty() || state.nodes.is_empty() {
            continue;
        }

        let mut output = vec![0.0; 1024];
        let mut max_abs = 0.0f32;
        for _ in 0..200 {
            audio_state.process(&mut output, None, &rx);
            for &s in &output {
                max_abs = max_abs.max(s.abs());
            }
        }

        drop(audio_state);
        println!("  Max amplitude when stopped: {max_abs}");
        if max_abs >= 0.001 {
            println!(
                "  ERROR: Preset {preset:?} produced sound when not playing (max_abs={max_abs})!"
            );
            failed.push((preset, max_abs));
        }
    }

    assert!(
        failed.is_empty(),
        "The following presets produced sound when NOT playing: {failed:?}"
    );
}

#[test]
fn test_all_presets_no_nan_or_infinity() {
    let registry = &*REGISTRY;
    let mut failed = Vec::new();

    for &preset in ALL_PRESETS {
        audio_engine::buffer_pool::clear_global_pool();
        println!("Testing for NaN/Infinity in preset: {preset:?}");

        let (mut audio_state, rx, state, node_defs) = setup_preset(preset, registry, true, true);

        if node_defs.is_empty() || state.nodes.is_empty() {
            println!("  Skipping preset: {preset:?}");
            continue;
        }

        let mut output = vec![0.0; 1024];
        let mut found_bad = false;
        let mut bad_block = 0;
        let mut bad_sample_idx = 0;
        let mut bad_value = 0.0f32;

        for block in 0..500 {
            audio_state.process(&mut output, None, &rx);
            for (i, &s) in output.iter().enumerate() {
                if !s.is_finite() {
                    found_bad = true;
                    bad_block = block;
                    bad_sample_idx = i;
                    bad_value = s;
                    break;
                }
            }
            if found_bad {
                break;
            }
        }

        drop(audio_state);

        if found_bad {
            println!(
                "  ERROR: Preset {preset:?} produced non-finite value {bad_value} at block {bad_block}, sample {bad_sample_idx}!"
            );
            failed.push((preset, bad_block, bad_sample_idx, format!("{bad_value}")));
        }
    }

    assert!(
        failed.is_empty(),
        "The following presets produced NaN/Infinity values: {failed:?}"
    );
}

#[test]
fn test_all_presets_stereo_balance() {
    let registry = &*REGISTRY;
    let mut failed = Vec::new();

    for &preset in ALL_PRESETS {
        audio_engine::buffer_pool::clear_global_pool();
        println!("Testing stereo balance for preset: {preset:?}");

        let (mut audio_state, rx, state, node_defs) = setup_preset(preset, registry, true, true);

        if node_defs.is_empty() || state.nodes.is_empty() {
            println!("  Skipping preset: {preset:?}");
            continue;
        }

        let mut output = vec![0.0; 1024];
        let mut sum_left = 0.0f64;
        let mut sum_right = 0.0f64;

        for _ in 0..500 {
            audio_state.process(&mut output, None, &rx);
            for frame in 0..512 {
                sum_left += f64::from(output[frame * 2]).abs();
                sum_right += f64::from(output[frame * 2 + 1]).abs();
            }
        }

        drop(audio_state);

        // Skip silent presets
        let total = sum_left + sum_right;
        if total < 1e-6 {
            println!("  Skipping silent preset: {preset:?}");
            continue;
        }

        let balance = sum_left / total; // 0.5 = perfectly centered
        println!("  Balance (L/(L+R)): {balance:.4}");

        // Allow ±0.3 tolerance for presets with stereo effects
        if !(0.2..=0.8).contains(&balance) {
            println!("  ERROR: Preset {preset:?} has extreme stereo imbalance: {balance:.4}");
            failed.push((preset, balance));
        }
    }

    assert!(
        failed.is_empty(),
        "Presets with extreme stereo imbalance: {failed:?}"
    );
}
