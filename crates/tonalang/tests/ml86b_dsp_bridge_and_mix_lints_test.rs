//! End-to-end verification suite for `ML.86b`:
//! 1. `ML.84` + `ML.85` DSP parameter/mode `Tona` bridge (`Reverb`, `Chorus`, `TapeEffect`,
//!    `MasterBus`, `PolySynth`, `Drum`, and discrete `KickSynth`/`SnareSynth`/`HiHatSynth`/`ClapSynth`).
//! 2. `.vel(scale)` on `@v`-locked steps (`>= 8.0 dB` RMS drop) and `<chord>` cluster variables
//!    (`[c1@0.8:1bar ch2@0.75:1bar]`) rendering audible polyphonic chord tones without `C1` sub-note errors.
//! 3. Deterministic mix processing-budget lints (`W012`–`W015`), `AudioAnalysisReport` surfacing,
//!    and `AudioAnalyzer::measure_limiter_load_db` hidden limiter-load metrology.

use std::collections::BTreeSet;

use tonalang::{
    AudioAnalyzer, MixLintCode,
    analysis::{
        WARN_DOUBLE_MASTERING_INTO_MASTER_BUS, WARN_EXCESSIVE_BUS_STEREO_WIDTH,
        WARN_SERIAL_BRICKWALL_LIMITERS, WARN_STACKED_ENCLOSURE_NOTCHES,
    },
    audio_engine_bridge::compile_to_serialized_graph,
    compile, format_script,
    runtime::AudioRuntime,
    types::CompiledGraph,
};

const SAMPLE_RATE: f32 = 44_100.0;
const SILENCE_FLOOR_DBFS: f64 = -120.0;

fn compile_clean(src: &str) -> CompiledGraph {
    let res = compile(src);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics, got: {:?}\nSource:\n{src}",
        res.diagnostics
    );
    res.graph.expect("compiled graph")
}

fn assert_tona_fmt_idempotent(src: &str) {
    let formatted = format_script(src);
    let twice = format_script(&formatted);
    assert_eq!(formatted, twice, "format_script must be idempotent");
    let graph = compile_clean(&formatted);
    assert!(
        !graph.nodes.is_empty(),
        "formatted script must produce non-empty graph"
    );
}

fn render_stereo(graph: CompiledGraph, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(graph, false);
    rt.set_subsystem_mask(audio_engine::RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
    rt.render_offline(duration_secs)
}

fn slice_rms_dbfs(left: &[f32], right: &[f32], start_s: f32, end_s: f32) -> f64 {
    let i0 = ((start_s * SAMPLE_RATE) as usize).min(left.len());
    let i1 = ((end_s * SAMPLE_RATE) as usize).clamp(i0, left.len().min(right.len()));
    if i1 <= i0 {
        return SILENCE_FLOOR_DBFS;
    }
    let mut sum_sq = 0.0_f64;
    for i in i0..i1 {
        let l = f64::from(left[i]);
        let r = f64::from(right[i]);
        sum_sq += f64::midpoint(l * l, r * r);
    }
    let rms = (sum_sq / ((i1 - i0) as f64)).sqrt();
    if rms <= 1.0e-6 {
        SILENCE_FLOOR_DBFS
    } else {
        20.0 * rms.log10()
    }
}

fn goertzel_power_db(samples: &[f32], target_hz: f64) -> f64 {
    if samples.is_empty() {
        return SILENCE_FLOOR_DBFS;
    }
    let n = samples.len() as f64;
    let omega = core::f64::consts::TAU * target_hz / f64::from(SAMPLE_RATE);
    let coeff = 2.0 * omega.cos();
    let mut s_prev = 0.0_f64;
    let mut s_prev2 = 0.0_f64;
    for &x in samples {
        let s = f64::from(x) + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    let power = (s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2) / (n * n);
    if power <= 1.0e-12 {
        SILENCE_FLOOR_DBFS
    } else {
        10.0 * power.log10()
    }
}

#[test]
fn test_ml86b_reverb_time_decay_rt60_size_er_level_plate_and_gated() {
    let plate_long_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
lead = Saw(cutoff: 2.6khz, attack: 5ms, decay: 180ms, sustain: 0.0, release: 60ms)
    .reverb(#plate, mix: 0.6, decay: 3.6s, size: 1.35, er_level: 0.45)

#main 1bar {
    lead [<C4 E4 G4>:1/4 _ _ _]
}
";
    let plate_short_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
lead = Saw(cutoff: 2.6khz, attack: 5ms, decay: 180ms, sustain: 0.0, release: 60ms)
    .reverb(#plate, mix: 0.6, decay: 120ms, size: 0.55, er_level: 0.1)

#main 1bar {
    lead [<C4 E4 G4>:1/4 _ _ _]
}
";
    let unitless_and_gated_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
snare = Drum(#snare).reverb(mode: #gated, mix: 0.5, decay: 0.65, size: 1.1, er_level: 0.35)

#main 1bar {
    snare [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}
";
    assert_tona_fmt_idempotent(plate_long_src);
    assert_tona_fmt_idempotent(unitless_and_gated_src);

    let g_long = compile_clean(plate_long_src);
    let (ser_long, map_long) = compile_to_serialized_graph(&g_long);
    let rev_long_id = map_long
        .iter()
        .find(|(k, _)| k.contains("reverb"))
        .map(|(_, &id)| id)
        .expect("reverb node");
    let rev_long_params = &ser_long.nodes[&rev_long_id].parameters;
    assert_eq!(rev_long_params.get("mode").copied(), Some(3.0));
    assert_eq!(rev_long_params.get("rt60").copied(), Some(3.6));
    assert_eq!(rev_long_params.get("size").copied(), Some(1.35));
    assert_eq!(rev_long_params.get("er_level").copied(), Some(0.45));
    assert!(
        !rev_long_params.contains_key("decay"),
        "Time-unit `decay: 3.6s` on Reverb must route to `rt60`, not normalized `decay`: {rev_long_params:?}"
    );

    let g_gated = compile_clean(unitless_and_gated_src);
    let (ser_gated, map_gated) = compile_to_serialized_graph(&g_gated);
    let rev_gated_id = map_gated
        .iter()
        .find(|(k, _)| k.contains("reverb"))
        .map(|(_, &id)| id)
        .expect("gated reverb node");
    let rev_gated_params = &ser_gated.nodes[&rev_gated_id].parameters;
    assert_eq!(rev_gated_params.get("mode").copied(), Some(4.0));
    assert_eq!(rev_gated_params.get("decay").copied(), Some(0.65));
    assert!(
        !rev_gated_params.contains_key("rt60"),
        "Unitless `decay: 0.65` on Reverb must stay on `decay`: {rev_gated_params:?}"
    );

    let (l_long, r_long) = render_stereo(g_long, 2.0);
    let (l_short, r_short) = render_stereo(compile_clean(plate_short_src), 2.0);
    let tail_long_db = slice_rms_dbfs(&l_long, &r_long, 0.55, 1.55);
    let tail_short_db = slice_rms_dbfs(&l_short, &r_short, 0.55, 1.55);
    assert!(
        tail_long_db - tail_short_db >= 10.0,
        "Expected `Reverb(decay: 2.4s)` tail ({tail_long_db:.2} dBFS) to exceed `decay: 120ms` ({tail_short_db:.2} dBFS) by >= 10 dB"
    );
}

#[test]
fn test_ml86b_chorus_classic_ensemble_dimension_and_warmth() {
    let ens_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
pad = PolySynth(waveform: #saw, voices: 4, cutoff: 3.5khz)
    .chorus(#ensemble, mix: 0.65, warmth: 0.75)

#main 1bar {
    pad [C4:1bar]
}
";
    let dim_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
pad = PolySynth(waveform: #saw, voices: 4, cutoff: 3.5khz)
    .chorus(mode: #dimension, mix: 0.6, warmth: 0.15)

#main 1bar {
    pad [C4:1bar]
}
";
    let classic_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
pad = PolySynth(waveform: #saw, voices: 4, cutoff: 3.5khz)
    .chorus(mode: #classic, mix: 0.5, rate: 0.8hz, depth: 0.4)

#main 1bar {
    pad [C4:1bar]
}
";
    assert_tona_fmt_idempotent(ens_src);
    assert_tona_fmt_idempotent(dim_src);
    assert_tona_fmt_idempotent(classic_src);

    for (src, expected_mode) in [(classic_src, 0.0), (ens_src, 1.0), (dim_src, 2.0)] {
        let g = compile_clean(src);
        let (ser, map) = compile_to_serialized_graph(&g);
        let ch_id = map
            .iter()
            .find(|(k, _)| k.contains("chorus"))
            .map(|(_, &id)| id)
            .expect("chorus node");
        assert_eq!(
            ser.nodes[&ch_id].parameters.get("mode").copied(),
            Some(expected_mode)
        );
    }

    let (l_ens, r_ens) = render_stereo(compile_clean(ens_src), 1.5);
    let (l_dim, r_dim) = render_stereo(compile_clean(dim_src), 1.5);
    let rep_ens = AudioAnalyzer::analyze_samples(&l_ens, &r_ens, SAMPLE_RATE, 120.0);
    let rep_dim = AudioAnalyzer::analyze_samples(&l_dim, &r_dim, SAMPLE_RATE, 120.0);
    assert!(
        rep_ens.side_rms_db > -36.0 && rep_dim.side_rms_db > -36.0,
        "Expected Ensemble and Dimension Chorus to generate wide stereo Side energy, got ens={} dim={}",
        rep_ens.side_rms_db,
        rep_dim.side_rms_db
    );
    assert!(
        rep_dim.phase_correlation >= 0.45,
        "Dimension Chorus must remain mono-safe (corr >= 0.45), got {}",
        rep_dim.phase_correlation
    );
    assert!(
        rep_ens.spectral_centroid_hz < rep_dim.spectral_centroid_hz,
        "Higher BBD `warmth: 0.75` should yield a warmer (lower) centroid than `warmth: 0.15`: ens={} vs dim={}",
        rep_ens.spectral_centroid_hz,
        rep_dim.spectral_centroid_hz
    );
}

#[test]
fn test_ml86b_tape_head_bump_flutter_rate_and_master_bus_transparent() {
    let bump_hi_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
bass = Sine(gain: -14db).tape(drive: 0.25, head_bump: 0.9, flutter: 0.05, flutter_rate: 8.5hz, mix: 1.0)

#main 1bar {
    bass [D2:1bar]
}
";
    let bump_lo_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
bass = Sine(gain: -14db).tape(drive: 0.25, head_bump: 0.0, flutter: 0.05, flutter_rate: 8.5hz, mix: 1.0)

#main 1bar {
    bass [D2:1bar]
}
";
    let default_master_src = "\
bpm: 120
master = MasterBus()
tone = Sine(gain: -18db)

#main 2bars {
    tone [A4:2bars]
}
";
    let transparent_master_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
tone = Sine(gain: -18db)

#main 2bars {
    tone [A4:2bars]
}
";
    let raw_master_src = "\
bpm: 120
mastering: #raw
tone = Sine(gain: -18db)

#main 2bars {
    tone [A4:2bars]
}
";
    assert_tona_fmt_idempotent(bump_hi_src);
    assert_tona_fmt_idempotent(transparent_master_src);

    let g_hi = compile_clean(bump_hi_src);
    let (ser_hi, map_hi) = compile_to_serialized_graph(&g_hi);
    let tape_id = map_hi
        .iter()
        .find(|(k, _)| k.contains("tape"))
        .map(|(_, &id)| id)
        .expect("tape node");
    assert_eq!(
        ser_hi.nodes[&tape_id].parameters.get("head_bump").copied(),
        Some(0.9)
    );
    assert_eq!(
        ser_hi.nodes[&tape_id]
            .parameters
            .get("flutter_rate")
            .copied(),
        Some(8.5)
    );
    let master_id = map_hi["master"];
    assert_eq!(
        ser_hi.nodes[&master_id].parameters.get("preset").copied(),
        Some(5.0)
    );

    let (l_hi, r_hi) = render_stereo(g_hi, 1.5);
    let (l_lo, r_lo) = render_stereo(compile_clean(bump_lo_src), 1.5);
    let rms_hi = slice_rms_dbfs(&l_hi, &r_hi, 0.2, 1.4);
    let rms_lo = slice_rms_dbfs(&l_lo, &r_lo, 0.2, 1.4);
    assert!(
        rms_hi > rms_lo + 1.2,
        "Expected ~73 Hz D2 fundamental through `head_bump: 0.9` ({rms_hi:.2} dBFS) to boost low end vs `head_bump: 0.0` ({rms_lo:.2} dBFS)"
    );

    let club_master_src = "\
bpm: 120
master = MasterBus(preset: #club)
tone = Sine(gain: -18db)

#main 2bars {
    tone [A4:2bars]
}
";
    let (l_tr, r_tr) = render_stereo(compile_clean(transparent_master_src), 4.0);
    let (l_raw, r_raw) = render_stereo(compile_clean(raw_master_src), 4.0);
    let (l_def, r_def) = render_stereo(compile_clean(default_master_src), 4.0);
    let (l_club, r_club) = render_stereo(compile_clean(club_master_src), 4.0);
    let rms_tr = slice_rms_dbfs(&l_tr, &r_tr, 1.5, 3.8);
    let rms_raw = slice_rms_dbfs(&l_raw, &r_raw, 1.5, 3.8);
    let rms_def = slice_rms_dbfs(&l_def, &r_def, 1.5, 3.8);
    let rms_club = slice_rms_dbfs(&l_club, &r_club, 1.5, 3.8);
    assert!(
        (rms_tr - rms_raw).abs() < 0.35
            && (rms_def - rms_raw).abs() < 0.35
            && rms_club > rms_def + 1.5,
        "ML.95: expected both implicit default MasterBus ({rms_def:.2} dBFS) and `MasterBus(preset: #transparent)` ({rms_tr:.2} dBFS) to stay uncolored within 0.35 dB of `#raw` ({rms_raw:.2} dBFS) while opt-in `MasterBus(preset: #club)` boosts ({rms_club:.2} dBFS)"
    );
}

#[test]
fn test_ml86b_polysynth_slop_sync_fm_filters_and_drums_analog_drift() {
    let synth_mod_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
lead = PolySynth(
    waveform: #saw,
    voices: 6,
    unison: 0.65,
    spread: 0.8,
    slop: 0.6,
    osc_sync: 0.55,
    fm_amount: 0.45,
    cutoff: 3.8khz,
    res: 0.35,
    filter_type: #diode,
)

#main 1bar {
    lead [A3:1bar]
}
";
    let synth_plain_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
lead = PolySynth(
    waveform: #saw,
    voices: 6,
    unison: 0.65,
    spread: 0.8,
    slop: 0.0,
    osc_sync: 0.0,
    fm_amount: 0.0,
    cutoff: 3.8khz,
    res: 0.35,
    filter_type: #sallen_key_hp,
)

#main 1bar {
    lead [A3:1bar]
}
";
    assert_tona_fmt_idempotent(synth_mod_src);
    let g_mod = compile_clean(synth_mod_src);
    let (ser_mod, map_mod) = compile_to_serialized_graph(&g_mod);
    let lead_params = &ser_mod.nodes[&map_mod["lead"]].parameters;
    assert_eq!(lead_params.get("slop").copied(), Some(0.6));
    assert_eq!(lead_params.get("osc_sync").copied(), Some(0.55));
    assert_eq!(lead_params.get("fm_amount").copied(), Some(0.45));
    assert_eq!(lead_params.get("spread").copied(), Some(0.8));
    assert_eq!(lead_params.get("filter_type").copied(), Some(8.0));

    let g_plain = compile_clean(synth_plain_src);
    let (ser_plain, map_plain) = compile_to_serialized_graph(&g_plain);
    assert_eq!(
        ser_plain.nodes[&map_plain["lead"]]
            .parameters
            .get("filter_type")
            .copied(),
        Some(7.0)
    );

    let (l_mod, r_mod) = render_stereo(g_mod, 1.2);
    let (l_pln, r_pln) = render_stereo(g_plain, 1.2);
    let diff_energy: f64 = l_mod
        .iter()
        .zip(&l_pln)
        .map(|(&a, &b)| {
            let d = f64::from(a) - f64::from(b);
            d * d
        })
        .sum::<f64>()
        / (l_mod.len() as f64);
    assert!(
        diff_energy > 1.0e-4
            && slice_rms_dbfs(&l_mod, &r_mod, 0.1, 1.0) > -28.0
            && slice_rms_dbfs(&l_pln, &r_pln, 0.1, 1.0) > -38.0,
        "Expected PolySynth slop/osc_sync/fm_amount/diode and korg35_hp to produce audible distinct audio, diff_energy={diff_energy}"
    );

    let drums_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
shk  = Drum(#shaker, analog_drift: 0.5)
gui  = Drum(#guiro, analog_drift: 0.5)
tamb = Drum(#tambourine, analog_drift: 0.55)
ks   = KickSynth(tune: 52hz, decay: 240ms, analog_drift: 0.45)
ss   = SnareSynth(tune: 185hz, snappy: 0.6, analog_drift: 0.45)
hs   = HiHatSynth(mode: #open, decay: 220ms, analog_drift: 0.45)
cs   = ClapSynth(decay: 180ms, analog_drift: 0.45)

#main 1bar {
    shk  [x _ x _  x _ x _  x _ x _  x _ x _]
    gui  [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    tamb [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
}
";
    assert_tona_fmt_idempotent(drums_src);
    let g_drums = compile_clean(drums_src);
    let (ser_drums, map_drums) = compile_to_serialized_graph(&g_drums);
    assert_eq!(
        ser_drums.nodes[&map_drums["shk"]]
            .parameters
            .get("pad2_model")
            .copied(),
        Some(11.0)
    );
    assert_eq!(
        ser_drums.nodes[&map_drums["gui"]]
            .parameters
            .get("pad2_model")
            .copied(),
        Some(12.0)
    );
    let tamb_model_key = format!(
        "pad{}_model",
        audio_engine::modules::drum_machine::PAD_IDX_TAMBOURINE
    );
    assert_eq!(
        ser_drums.nodes[&map_drums["tamb"]]
            .parameters
            .get(&tamb_model_key)
            .copied(),
        Some(13.0)
    );
    for id in ["shk", "gui", "tamb", "ks", "ss", "hs", "cs"] {
        assert!(
            ser_drums.nodes[&map_drums[id]]
                .parameters
                .get("analog_drift")
                .copied()
                .unwrap_or(0.0)
                >= 0.4,
            "Expected `analog_drift` translated on `{id}`, got: {:?}",
            ser_drums.nodes[&map_drums[id]].parameters
        );
    }
    let (l_d, r_d) = render_stereo(g_drums, 2.0);
    let drums_rms = slice_rms_dbfs(&l_d, &r_d, 0.0, 2.0);
    assert!(
        drums_rms > -32.0,
        "Expected shaker + guiro + tambourine pattern to render audibly (> -32 dBFS), got {drums_rms:.2} dBFS"
    );
}

#[test]
fn test_ml86b_vel_scale_and_chord_cluster_variables_in_patterns() {
    let full_vel_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
lead = PolySynth(waveform: #saw, vel_to_amp: 1.0, cutoff: 4khz)

#main 1bar {
    lead [C4@0.9 E4@0.9 G4@0.9 B4@0.9]
}
";
    let scaled_vel_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
lead = PolySynth(waveform: #saw, vel_to_amp: 1.0, cutoff: 4khz)

#main 1bar {
    lead [C4@0.9 E4@0.9 G4@0.9 B4@0.9].vel(0.25)
}
";
    assert_tona_fmt_idempotent(scaled_vel_src);
    let (l_full, r_full) = render_stereo(compile_clean(full_vel_src), 2.0);
    let (l_quarter, r_quarter) = render_stereo(compile_clean(scaled_vel_src), 2.0);
    let rms_full = slice_rms_dbfs(&l_full, &r_full, 0.05, 1.9);
    let rms_quarter = slice_rms_dbfs(&l_quarter, &r_quarter, 0.05, 1.9);
    assert!(
        rms_full - rms_quarter >= 8.0,
        "Expected `.vel(0.25)` on `@0.9`-locked notes to drop RMS by >= 8.0 dB, got full={rms_full:.2} dBFS vs scaled={rms_quarter:.2} dBFS"
    );

    let chord_vars_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
c1  = <A3 E4 C#5>
ch2 = <D3 A3 F#4>
pad = PolySynth(waveform: #saw, voices: 6, cutoff: 3.5khz)

#main 2bars {
    pad [c1@0.8:1bar ch2@0.75:1bar]
}
";
    assert_tona_fmt_idempotent(chord_vars_src);
    let g_chords = compile_clean(chord_vars_src);
    let bar1_notes: BTreeSet<u8> = g_chords
        .events
        .iter()
        .filter(|e| e.target_id == "pad" && e.time_in_beats < 2.0)
        .filter_map(|e| e.params.get("note").and_then(serde_json::Value::as_f64))
        .map(|m| m.round() as u8)
        .collect();
    let bar2_notes: BTreeSet<u8> = g_chords
        .events
        .iter()
        .filter(|e| e.target_id == "pad" && e.time_in_beats >= 3.9 && e.time_in_beats < 6.0)
        .filter_map(|e| e.params.get("note").and_then(serde_json::Value::as_f64))
        .map(|m| m.round() as u8)
        .collect();
    assert_eq!(
        bar1_notes,
        BTreeSet::from([57, 64, 73]),
        "`c1@0.8:1bar` must schedule <A3 E4 C#5> {{57, 64, 73}} and NEVER MIDI 24 (`C1`)"
    );
    assert_eq!(
        bar2_notes,
        BTreeSet::from([50, 57, 66]),
        "`ch2@0.75:1bar` must schedule <D3 A3 F#4> {{50, 57, 66}}"
    );

    let (l_ch, r_ch) = render_stereo(g_chords, 4.0);
    let bar1_rms = slice_rms_dbfs(&l_ch, &r_ch, 0.1, 1.8);
    let bar2_rms = slice_rms_dbfs(&l_ch, &r_ch, 2.1, 3.8);
    assert!(
        bar1_rms > -28.0 && bar2_rms > -28.0,
        "Expected audible polyphonic chord bars (> -28 dBFS), got bar1={bar1_rms:.2}, bar2={bar2_rms:.2}"
    );
    let bar1_slice = &l_ch[(0.2 * SAMPLE_RATE) as usize..(1.6 * SAMPLE_RATE) as usize];
    let bar2_slice = &l_ch[(2.2 * SAMPLE_RATE) as usize..(3.6 * SAMPLE_RATE) as usize];
    let p_a3 = goertzel_power_db(bar1_slice, 220.0);
    let p_e4 = goertzel_power_db(bar1_slice, 329.63);
    let p_cs5 = goertzel_power_db(bar1_slice, 554.37);
    let p_sub_c1 = goertzel_power_db(bar1_slice, 32.70);
    assert!(
        p_a3 > p_sub_c1 + 20.0 && p_e4 > p_sub_c1 + 15.0 && p_cs5 > p_sub_c1 + 12.0,
        "Bar 1 must contain A3/E4/C#5 without 32.7 Hz C1 sub-note: A3={p_a3:.1}, E4={p_e4:.1}, C#5={p_cs5:.1}, C1={p_sub_c1:.1}"
    );
    let p_d3 = goertzel_power_db(bar2_slice, 146.83);
    let p_fs4 = goertzel_power_db(bar2_slice, 369.99);
    assert!(
        p_d3 > -45.0 && p_fs4 > -48.0,
        "Bar 2 must contain D3 and F#4 tones: D3={p_d3:.1}, F#4={p_fs4:.1}"
    );
}

#[test]
fn test_ml86b_processing_budget_lints_w012_to_w015_positive_and_negative() {
    for lint in MixLintCode::ALL {
        assert_tona_fmt_idempotent(lint.metadata().trigger_example);
    }

    // W012 positive vs clean negative
    let w012_bad = compile_clean(
        r#"master = MasterBus(preset: #transparent)
drums = Bus(Drum(#kick), Drum(#snare)).limit(ceiling: -1db)
final_lim = Limiter(ceiling: -1db)
drums -> final_lim -> out
"#,
    );
    let w012_warns = AudioAnalyzer::lint_processing_budget(&w012_bad);
    assert!(
        w012_warns
            .iter()
            .any(|w| w.code == WARN_SERIAL_BRICKWALL_LIMITERS),
        "Expected W012 for serial limiters, got: {w012_warns:?}"
    );
    let w012_clean = compile_clean(
        r#"master = MasterBus(preset: #transparent)
drums = Bus(Drum(#kick), Drum(#snare)).compress(thresh: -14db, ratio: 2.5)
"#,
    );
    assert!(
        AudioAnalyzer::lint_processing_budget(&w012_clean).is_empty(),
        "Single glue compressor into #transparent MasterBus must emit 0 warnings"
    );

    // W013 positive (serial 2-cut AND graph-wide 3-cut) vs clean negative
    let w013_serial = compile_clean(
        r#"master = MasterBus(preset: #transparent)
lead = Saw().eq(peak2_freq: 2.85khz, peak2_gain: -3.5db)
bus = Bus(lead).eq(peak2_freq: 3.1khz, peak2_gain: -3db)
"#,
    );
    assert!(
        AudioAnalyzer::lint_processing_budget(&w013_serial)
            .iter()
            .any(|w| w.code == WARN_STACKED_ENCLOSURE_NOTCHES),
        "Expected W013 for 2 serial 2.5-3.3 kHz cuts"
    );
    let w013_parallel = compile_clean(
        r#"master = MasterBus(preset: #transparent)
a = Saw().eq(peak2_freq: 2.6khz, peak2_gain: -2.5db)
b = Pulse().eq(peak2_freq: 2.9khz, peak2_gain: -3db)
c = Triangle().eq(peak2_freq: 3.2khz, peak2_gain: -4db)
"#,
    );
    assert!(
        AudioAnalyzer::lint_processing_budget(&w013_parallel)
            .iter()
            .any(|w| w.code == WARN_STACKED_ENCLOSURE_NOTCHES),
        "Expected W013 for 3 parallel 2.5-3.3 kHz cuts across graph"
    );
    let w013_clean = compile_clean(
        r#"master = MasterBus(preset: #transparent)
lead = Saw().eq(peak1_freq: 350hz, peak1_gain: -3db, peak2_freq: 2.9khz, peak2_gain: -1.2db)
"#,
    );
    assert!(
        AudioAnalyzer::lint_processing_budget(&w013_clean).is_empty(),
        "350 Hz mud cut + gentle -1.2 dB dip must emit 0 W013 warnings"
    );

    // W014 positive vs clean negative
    let w014_bad = compile_clean(
        r#"master = MasterBus(preset: #transparent)
synths = Bus(Saw(), Pulse()).width(1.85)
"#,
    );
    assert!(
        AudioAnalyzer::lint_processing_budget(&w014_bad)
            .iter()
            .any(|w| w.code == WARN_EXCESSIVE_BUS_STEREO_WIDTH),
        "Expected W014 for StereoImager width 1.85 on Bus"
    );
    let w014_clean = compile_clean(
        r#"master = MasterBus(preset: #transparent)
synths = Bus(Saw(), Pulse()).width(1.35)
solo_fx = Saw().width(1.8)
"#,
    );
    assert!(
        AudioAnalyzer::lint_processing_budget(&w014_clean).is_empty(),
        "Bus width <= 1.65 and single-track StereoImager must emit 0 W014 warnings"
    );

    // W015 positive vs #transparent / #raw / sidechain clean negatives
    let w015_bad = compile_clean(
        "mix_bus = Bus(Drum(#kick), Saw()).compress(thresh: -14db, ratio: 3).limit(ceiling: -1db)\n",
    );
    let w015_warns = AudioAnalyzer::lint_processing_budget(&w015_bad);
    assert!(
        w015_warns
            .iter()
            .any(|w| w.code == WARN_DOUBLE_MASTERING_INTO_MASTER_BUS),
        "Expected W015 for custom comp+limit bus feeding default active MasterBus, got: {w015_warns:?}"
    );
    let mut rep = AudioAnalyzer::new(SAMPLE_RATE).analyze(&[0.0; 512], &[0.0; 512], 120.0);
    rep.processing_budget_warnings = w015_warns;
    let md = rep.to_markdown();
    assert!(
        md.contains("Mix Processing-Budget Warnings") && md.contains("W015"),
        "Markdown report must surface processing_budget_warnings:\n{md}"
    );

    let w015_transparent = compile_clean(
        r#"master = MasterBus(preset: #transparent)
mix_bus = Bus(Drum(#kick), Saw()).compress(thresh: -14db, ratio: 3).limit(ceiling: -1db)
"#,
    );
    assert!(
        !AudioAnalyzer::lint_processing_budget(&w015_transparent)
            .iter()
            .any(|w| w.code == WARN_DOUBLE_MASTERING_INTO_MASTER_BUS),
        "`MasterBus(preset: #transparent)` must clear W015"
    );

    let w015_sidechain_clean = compile_clean(
        r#"kick = Drum(#kick)
bass = Saw().limit(ceiling: -2db)
kick.duck(bass, amount: 0.75)
"#,
    );
    assert!(
        !AudioAnalyzer::lint_processing_budget(&w015_sidechain_clean)
            .iter()
            .any(|w| w.code == WARN_DOUBLE_MASTERING_INTO_MASTER_BUS),
        "Keyed sidechain ducker (`kick.duck(bass)`) must not false-trigger W015"
    );
}

#[test]
fn test_ml95_processing_budget_lint_syncs_transparent_master_bus_defaults() {
    // (a) Default MasterBus eq_peak2_freq is 4000 Hz (outside 2.5-3.3 kHz), so cutting
    // `eq_peak2_gain: -3db` alongside a single 2.8 kHz track cut must emit 0 false W013.
    let w013_master_4khz_clean = compile_clean(
        r#"master = MasterBus(eq_peak2_gain: -3db)
lead = Saw().eq(peak2_freq: 2.8khz, peak2_gain: -3db)
"#,
    );
    assert!(
        !AudioAnalyzer::lint_processing_budget(&w013_master_4khz_clean)
            .iter()
            .any(|w| w.code == WARN_STACKED_ENCLOSURE_NOTCHES),
        "`MasterBus(eq_peak2_gain: -3db)` (4 kHz default) + one 2.8 kHz cut must emit 0 false W013"
    );
    // Explicit 2.9 kHz master cut + 2.8 kHz track cut still emits W013.
    let w013_master_explicit_2900 = compile_clean(
        r#"master = MasterBus(eq_peak2_freq: 2.9khz, eq_peak2_gain: -3db)
lead = Saw().eq(peak2_freq: 2.8khz, peak2_gain: -3db)
"#,
    );
    assert!(
        AudioAnalyzer::lint_processing_budget(&w013_master_explicit_2900)
            .iter()
            .any(|w| w.code == WARN_STACKED_ENCLOSURE_NOTCHES),
        "Explicit 2.9 kHz master cut + 2.8 kHz track cut must still emit W013"
    );

    // (b) Default MasterBus has `loudness_off = 1` by default, so disabling its compressor
    // (`comp_off: 1` or `comp_ratio: 1`) with `loudness_off` omitted emits 0 false W015.
    for clean_master in ["MasterBus(comp_off: 1)", "MasterBus(comp_ratio: 1)"] {
        let src = format!(
            r#"master = {clean_master}
mix_bus = Bus(Drum(#kick), Saw()).compress(thresh: -14db, ratio: 3).limit(ceiling: -1db)
"#
        );
        let warns = AudioAnalyzer::lint_processing_budget(&compile_clean(&src));
        assert!(
            !warns
                .iter()
                .any(|w| w.code == WARN_DOUBLE_MASTERING_INTO_MASTER_BUS),
            "`{clean_master}` with default loudness_off=1 must emit 0 false W015, got: {warns:?}"
        );
    }

    // Opt-in genre presets (`#club`, `#warm`, `#dynamic`, `#cinematic`) enable loudness
    // normalization by default (`loudness_off = 0`), and explicit `loudness_off: 0` on default
    // also enables it — both MUST still emit W015 when only `comp_off: 1` is set!
    for active_master in [
        "MasterBus(preset: #club, comp_off: 1)",
        "MasterBus(comp_off: 1, loudness_off: 0)",
    ] {
        let src = format!(
            r#"master = {active_master}
mix_bus = Bus(Drum(#kick), Saw()).compress(thresh: -14db, ratio: 3).limit(ceiling: -1db)
"#
        );
        let warns = AudioAnalyzer::lint_processing_budget(&compile_clean(&src));
        assert!(
            warns
                .iter()
                .any(|w| w.code == WARN_DOUBLE_MASTERING_INTO_MASTER_BUS),
            "`{active_master}` has active loudness normalizer and must emit W015, got: {warns:?}"
        );
    }
}

#[test]
fn test_ml86b_measure_limiter_load_db_clean_vs_crushed() {
    let clean_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
pad = PolySynth(waveform: #saw, voices: 4, cutoff: 2.5khz, gain: -10db)

#main 2bars {
    pad [<C3 G3 E4>:1bar <A2 E3 C4>:1bar]
}
";
    let crushed_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
pad = PolySynth(waveform: #saw, voices: 4, cutoff: 4khz, gain: 16db)
    .limit(thresh: -14db, ceiling: -1db)

#main 2bars {
    pad [<C3 G3 E4>:1bar <A2 E3 C4>:1bar]
}
";
    let clean_load_db =
        AudioAnalyzer::measure_limiter_load_db(&compile_clean(clean_src), 8.0, SAMPLE_RATE);
    let crushed_load_db =
        AudioAnalyzer::measure_limiter_load_db(&compile_clean(crushed_src), 8.0, SAMPLE_RATE);
    assert!(
        clean_load_db < 1.5,
        "Expected clean `#transparent` master limiter load < 1.5 dB, got {clean_load_db:.2} dB"
    );
    assert!(
        crushed_load_db >= 4.0,
        "Expected hot crushed limiter load >= 4.0 dB, got {crushed_load_db:.2} dB"
    );

    let w015_graph = compile_clean(
        "mix_bus = Bus(Drum(#kick), Saw()).compress(thresh: -14db, ratio: 3).limit(ceiling: -1db)\n",
    );
    let analyzer = AudioAnalyzer::new(SAMPLE_RATE);
    let mut rep = analyzer.analyze(&[0.0; 1024], &[0.0; 1024], 120.0);
    rep.processing_budget_warnings = AudioAnalyzer::lint_processing_budget(&w015_graph);
    rep.limiter_load_db = Some(crushed_load_db as f32);
    let md = analyzer.format_markdown_report(&rep);
    assert!(
        md.contains("Master Limiter Load:") && md.contains("Heavy crunch >= 3.0 dB"),
        "Expected `Master Limiter Load:` in formatted markdown report, got:\n{md}"
    );
    assert_eq!(
        md.matches("### Mix Processing-Budget Warnings").count(),
        1,
        "Expected `### Mix Processing-Budget Warnings` to appear exactly once, got:\n{md}"
    );
}

#[test]
fn test_ml86b_reverb_preset_override_and_clone_record_rt60_vs_short_tail() {
    let preset_exact_src = "\
bpm: 120
use stdlib.instruments.strings { StringMachine }
master = MasterBus(preset: #transparent)
pad = StringMachine(reverb.decay: 1.4s)

#main 1bar {
    pad [<C4 G4 E5>:1/4 _ _ _]
}
";
    assert_tona_fmt_idempotent(preset_exact_src);
    let g_preset_exact = compile_clean(preset_exact_src);
    let (ser_pl, map_pl) = compile_to_serialized_graph(&g_preset_exact);
    let rev_pl_id = map_pl
        .iter()
        .find(|(k, _)| k.contains("reverb"))
        .map(|(_, &id)| id)
        .expect("StringMachine reverb stage");
    let rev_pl_params = &ser_pl.nodes[&rev_pl_id].parameters;
    assert_eq!(rev_pl_params.get("rt60").copied(), Some(1.4));
    assert!(
        !rev_pl_params.contains_key("decay"),
        "`StringMachine(reverb.decay: 1.4s)` must clear preset `room`/`decay` so `rt60` is authoritative: {rev_pl_params:?}"
    );

    let preset_long_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
use stdlib.instruments.strings { StringMachine }
pad = StringMachine(attack: 10ms, release: 40ms, reverb.mix: 0.6, reverb.decay: 1.4s)
pad -> out

#main 1bar {
    pad [<C4 G4 E5>:1/4 _ _ _]
}
";
    let preset_short_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
use stdlib.instruments.strings { StringMachine }
pad = StringMachine(attack: 10ms, release: 40ms, reverb.mix: 0.6, reverb.decay: 120ms)
pad -> out

#main 1bar {
    pad [<C4 G4 E5>:1/4 _ _ _]
}
";
    let (l_pl, r_pl) = render_stereo(compile_clean(preset_long_src), 2.0);
    let (l_ps, r_ps) = render_stereo(compile_clean(preset_short_src), 2.0);
    let preset_tail_long_db = slice_rms_dbfs(&l_pl, &r_pl, 1.00, 1.50);
    let preset_tail_short_db = slice_rms_dbfs(&l_ps, &r_ps, 1.00, 1.50);
    assert!(
        preset_tail_long_db - preset_tail_short_db >= 4.0,
        "Expected `StringMachine(reverb.decay: 1.4s)` tail ({preset_tail_long_db:.2} dBFS) to exceed `120ms` ({preset_tail_short_db:.2} dBFS) by >= 4.0 dB"
    );

    let clone_long_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
pad1 = Saw(cutoff: 2.6khz, attack: 5ms, decay: 160ms, sustain: 0.0, release: 60ms)
    .reverb(#plate, mix: 0.6, decay: 0.5)
pad2 = pad1 { reverb.decay: 1.4s }

#main 1bar {
    pad2 [<C4 E4 G4>:1/4 _ _ _]
}
";
    let clone_short_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
pad1 = Saw(cutoff: 2.6khz, attack: 5ms, decay: 160ms, sustain: 0.0, release: 60ms)
    .reverb(#plate, mix: 0.6, decay: 0.5)
pad3 = pad1 { reverb.decay: 120ms }

#main 1bar {
    pad3 [<C4 E4 G4>:1/4 _ _ _]
}
";
    let clone_back_to_unitless_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
pad1 = Saw(cutoff: 2.6khz, attack: 5ms, decay: 160ms, sustain: 0.0, release: 60ms)
    .reverb(#plate, mix: 0.6, decay: 1.4s)
pad4 = pad1 { reverb.decay: 0.45 }

#main 1bar {
    pad4 [<C4 E4 G4>:1/4 _ _ _]
}
";
    assert_tona_fmt_idempotent(clone_long_src);
    let g_cl_long = compile_clean(clone_long_src);
    let (ser_cl, map_cl) = compile_to_serialized_graph(&g_cl_long);
    let pad2_rev_id = map_cl
        .iter()
        .find(|(k, _)| k.starts_with("pad2") && k.contains("reverb"))
        .map(|(_, &id)| id)
        .expect("pad2 cloned reverb node");
    let pad2_rev_params = &ser_cl.nodes[&pad2_rev_id].parameters;
    assert_eq!(pad2_rev_params.get("rt60").copied(), Some(1.4));
    assert!(
        !pad2_rev_params.contains_key("decay"),
        "`pad2 = pad1 {{ reverb.decay: 1.4s }}` must remove `decay` and set `rt60`: {pad2_rev_params:?}"
    );

    let g_cl_short = compile_clean(clone_short_src);
    let (ser_cs, map_cs) = compile_to_serialized_graph(&g_cl_short);
    let pad3_rev_id = map_cs
        .iter()
        .find(|(k, _)| k.starts_with("pad3") && k.contains("reverb"))
        .map(|(_, &id)| id)
        .expect("pad3 cloned reverb node");
    let pad3_rev_params = &ser_cs.nodes[&pad3_rev_id].parameters;
    assert!(
        (pad3_rev_params.get("rt60").copied().unwrap_or(0.0) - 0.12).abs() < 1.0e-5
            && !pad3_rev_params.contains_key("decay"),
        "`pad3 = pad1 {{ reverb.decay: 120ms }}` must set `rt60 = 0.12` without `decay`: {pad3_rev_params:?}"
    );

    let g_cl_unitless = compile_clean(clone_back_to_unitless_src);
    let (ser_cu, map_cu) = compile_to_serialized_graph(&g_cl_unitless);
    let pad4_rev_id = map_cu
        .iter()
        .find(|(k, _)| k.starts_with("pad4") && k.contains("reverb"))
        .map(|(_, &id)| id)
        .expect("pad4 cloned reverb node");
    let pad4_rev_params = &ser_cu.nodes[&pad4_rev_id].parameters;
    assert!(
        (pad4_rev_params.get("decay").copied().unwrap_or(0.0) - 0.45).abs() < 1.0e-5
            && !pad4_rev_params.contains_key("rt60"),
        "Unitless `pad4 = pad1 {{ reverb.decay: 0.45 }}` must clear `rt60` and set `decay = 0.45`: {pad4_rev_params:?}"
    );

    let (l_cl, r_cl) = render_stereo(g_cl_long, 2.0);
    let (l_cs, r_cs) = render_stereo(g_cl_short, 2.0);
    let clone_tail_long_db = slice_rms_dbfs(&l_cl, &r_cl, 0.55, 1.55);
    let clone_tail_short_db = slice_rms_dbfs(&l_cs, &r_cs, 0.55, 1.55);
    assert!(
        clone_tail_long_db - clone_tail_short_db >= 4.0,
        "Expected `pad2 {{ reverb.decay: 1.4s }}` tail ({clone_tail_long_db:.2} dBFS) to exceed `120ms` ({clone_tail_short_db:.2} dBFS) by >= 4.0 dB"
    );
}

#[test]
fn test_ml86b_reverb_out_of_range_diagnostics_and_time_unit_automation() {
    let bad_unitless_res = compile(
        r#"bpm: 120
lead = Saw().reverb(#plate, mix: 0.5, decay: 1.4)
#main 1bar {
    lead [C4:1/4 _ _ _]
}
"#,
    );
    assert!(
        bad_unitless_res
            .diagnostics
            .iter()
            .any(|d| d.severity == "error" && d.message.contains("out of range")),
        "Unitless `decay: 1.4` (> 0.999) on Reverb must emit out-of-range error diagnostic, got: {:?}",
        bad_unitless_res.diagnostics
    );

    let bad_time_res = compile(
        r#"bpm: 120
lead = Saw().reverb(#plate, mix: 0.5, decay: 50s)
#main 1bar {
    lead [C4:1/4 _ _ _]
}
"#,
    );
    assert!(
        bad_time_res
            .diagnostics
            .iter()
            .any(|d| d.severity == "error" && d.message.contains("out of range")),
        "Time-unit `decay: 50s` (> 30s rt60 max) on Reverb must emit out-of-range error diagnostic, got: {:?}",
        bad_time_res.diagnostics
    );

    let ramp_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
lead = Saw(cutoff: 2.2khz)
rev = Reverb(#plate, mix: 0.5, decay: 0.4s)
lead -> rev -> out

#main 2bars {
    lead [C4:1/4 _ _ _  C4:1/4 _ _ _]
    rev.decay 0.4s -> 2.8s over 2bars
}
";
    assert_tona_fmt_idempotent(ramp_src);
    let g_ramp = compile_clean(ramp_src);
    assert!(
        g_ramp.events.iter().any(|ev| {
            ev.event_type == "automate"
                && ev.target_id == "rev"
                && ev.params.get("parameter").and_then(|v| v.as_str()) == Some("rt60")
                && (ev
                    .params
                    .get("from")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0)
                    - 0.4)
                    .abs()
                    < 1.0e-6
                && (ev.params.get("to").and_then(|v| v.as_f64()).unwrap_or(0.0) - 2.8).abs()
                    < 1.0e-6
        }),
        "Expected `rev.decay 0.4s -> 2.8s over 2bars` to schedule `rt60` automation, got events: {:?}",
        g_ramp.events
    );

    let song_lane_src = "\
bpm: 120
master = MasterBus(preset: #transparent)
lead = Saw(cutoff: 2.2khz)
rev = Reverb(#plate, mix: 0.5, decay: 0.4s)
lead -> rev -> out

#phrase 4bars {
    lead [C4:1/4 _ _ _  C4:1/4 _ _ _]
}

song {
    #phrase
    rev.decay 1: 0.4s 3: 2.8s
}
";
    assert_tona_fmt_idempotent(song_lane_src);
    let g_lane = compile_clean(song_lane_src);
    assert!(
        g_lane.events.iter().any(|ev| {
            ev.event_type == "automate"
                && ev.target_id == "rev"
                && ev.params.get("parameter").and_then(|v| v.as_str()) == Some("rt60")
                && (ev
                    .params
                    .get("from")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0)
                    - 0.4)
                    .abs()
                    < 1.0e-6
                && (ev.params.get("to").and_then(|v| v.as_f64()).unwrap_or(0.0) - 2.8).abs()
                    < 1.0e-6
        }),
        "Expected `song {{ rev.decay 1: 0.4s 3: 2.8s }}` to schedule `rt60` automation, got events: {:?}",
        g_lane.events
    );
}
