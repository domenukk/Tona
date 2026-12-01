//! Comprehensive Instrument & DSP Module Quality Measurement Audit.
//!
//! Measures frequency response, dynamic range, RMS, peak level, LUFS, harmonic distortion,
//! and DC offset across all `audio_engine` synthesis engines, drums, filters, and effect processors.

use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};

use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};

fn write_wav(path: &Path, sample_rate: u32, left: &[f32], right: &[f32]) -> std::io::Result<()> {
    let mut file = File::create(path)?;
    let num_samples = left.len().min(right.len());
    let num_channels: u16 = 2;
    let bits_per_sample: u16 = 16;
    let byte_rate = sample_rate * (u32::from(num_channels)) * (u32::from(bits_per_sample) / 8);
    let block_align = num_channels * (bits_per_sample / 8);
    let data_chunk_size = (num_samples as u32) * (u32::from(num_channels)) * 2;
    let file_size = 36 + data_chunk_size;

    file.write_all(b"RIFF")?;
    file.write_all(&file_size.to_le_bytes())?;
    file.write_all(b"WAVE")?;
    file.write_all(b"fmt ")?;
    file.write_all(&16_u32.to_le_bytes())?;
    file.write_all(&1_u16.to_le_bytes())?;
    file.write_all(&num_channels.to_le_bytes())?;
    file.write_all(&sample_rate.to_le_bytes())?;
    file.write_all(&byte_rate.to_le_bytes())?;
    file.write_all(&block_align.to_le_bytes())?;
    file.write_all(&bits_per_sample.to_le_bytes())?;
    file.write_all(b"data")?;
    file.write_all(&data_chunk_size.to_le_bytes())?;

    for i in 0..num_samples {
        let s_l = (left[i].clamp(-1.0, 1.0) * 32767.0).round() as i16;
        let s_r = (right[i].clamp(-1.0, 1.0) * 32767.0).round() as i16;
        file.write_all(&s_l.to_le_bytes())?;
        file.write_all(&s_r.to_le_bytes())?;
    }
    Ok(())
}

struct InstrumentAudit {
    name: &'static str,
    category: &'static str,
    max_amp: f32,
    rms_db: f32,
    lufs: f32,
    crest_db: f32,
    centroid_hz: f32,
    transients: usize,
    dc_offset: f32,
    nan_inf_count: usize,
}

fn measure_instrument(
    name: &'static str,
    category: &'static str,
    script: &str,
    dur_secs: f32,
) -> InstrumentAudit {
    let compile_res = compile(script);
    assert!(
        compile_res.diagnostics.is_empty(),
        "[{name}] Compile error: {:?}",
        compile_res.diagnostics
    );
    let graph = compile_res.graph.expect("Compiled graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph.clone(), false);

    let (left, right) = runtime.render_offline(dur_secs);
    let safe_name: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let audit_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(
            || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target"),
            PathBuf::from,
        )
        .join("test_audit_wavs");
    std::fs::create_dir_all(&audit_dir).expect("create audit wav dir");
    let wav_path = audit_dir.join(format!("audit_{safe_name}.wav"));
    write_wav(&wav_path, sample_rate as u32, &left, &right).expect("write audit WAV file");
    assert!(
        std::fs::metadata(&wav_path)
            .expect("audit wav metadata")
            .len()
            > 44,
        "[{name}] audit WAV should exceed 44-byte header"
    );
    std::fs::remove_file(&wav_path).expect("remove audit wav");

    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, graph.bpm);

    let max_amp = left
        .iter()
        .chain(right.iter())
        .fold(0.0_f32, |m, &x| m.max(x.abs()));
    let avg_rms = f32::midpoint(report.rms_db_l, report.rms_db_r);

    InstrumentAudit {
        name,
        category,
        max_amp,
        rms_db: avg_rms,
        lufs: report.integrated_lufs,
        crest_db: report.crest_factor_db,
        centroid_hz: report.spectral_centroid_hz,
        transients: report.detected_transients_count,
        dc_offset: report.dc_offset_l.abs().max(report.dc_offset_r.abs()),
        nan_inf_count: report.nan_inf_count,
    }
}

#[test]
fn test_audit_all_instruments_and_modules() {
    let audits: Vec<InstrumentAudit> = vec![
        // --- DRUMS & PERCUSSION ---
        measure_instrument(
            "Kick (909 / Lo-Fi)",
            "Drums",
            r"
            bpm: 90
            kick = Drum(#kick, punch: 0.85, decay: 350ms)
            #part 2bars { kick [x@0.85 _ _ _  x@0.85 _ _ _  x@0.85 _ _ _  x@0.85 _ _ _] }
            ",
            4.0,
        ),
        measure_instrument(
            "Snare (Vintage Snappy)",
            "Drums",
            r"
            bpm: 90
            snare = Drum(#snare, snap: 0.80, tone: 190hz, decay: 200ms)
            #part 2bars { snare [_ _ _ _  x@0.80 _ _ _  _ _ _ _  x@0.80 _ _ _] }
            ",
            4.0,
        ),
        measure_instrument(
            "Clap (Stereo Warm)",
            "Drums",
            r"
            bpm: 90
            clap = Drum(#clap, spread: 0.75, decay: 150ms)
            #part 2bars { clap [_ _ _ _  x@0.75 _ _ _  _ _ _ _  x@0.75 _ _ _] }
            ",
            4.0,
        ),
        measure_instrument(
            "Closed Hat (Shuffling)",
            "Drums",
            r"
            bpm: 90
            hats_c = Drum(#hat_closed, brightness: 7.5khz, decay: 40ms)
            #part 2bars { hats_c [x@0.60 x@0.60 x@0.60 x@0.60  x@0.60 x@0.60 x@0.60 x@0.60  x@0.60 x@0.60 x@0.60 x@0.60  x@0.60 x@0.60 x@0.60 x@0.60] }
            ",
            4.0,
        ),
        measure_instrument(
            "Open Hat (Airy)",
            "Drums",
            r"
            bpm: 90
            hats_o = Drum(#hat_open, brightness: 7khz, decay: 240ms)
            #part 2bars { hats_o [_ _ x@0.65 _  _ _ x@0.65 _  _ _ x@0.65 _  _ _ x@0.65 _] }
            ",
            4.0,
        ),
        measure_instrument(
            "Percussion (Wood/Rim)",
            "Drums",
            r"
            bpm: 90
            perc = Drum(#perc, pitch: 350hz, decay: 100ms)
            #part 2bars { perc [x@0.60(5, 16)] }
            ",
            4.0,
        ),
        // --- BASS & SUB ---
        measure_instrument(
            "Sub Bass (Pure Sine)",
            "Bass",
            r"
            bpm: 90
            root: C2
            scale: #major
            sub = PolySynth(voices: 1, waveform: #sine, cutoff: 140hz, gain: 0.85)
            #part 2bars { sub [C1:8@0.75 E1:8@0.75 | F1:8@0.75 G1:8@0.75] }
            ",
            4.0,
        ),
        measure_instrument(
            "Warm Analog Bass",
            "Bass",
            r"
            bpm: 90
            root: C2
            scale: #major
            bass = PolySynth(voices: 1, waveform: #triangle, cutoff: 450hz, attack: 15ms, decay: 260ms, sustain: 0.40).tape(drive: 0.20, flutter: 0.05)
            #part 2bars { bass [C1@0.70 _ _ _  C2@0.70 _ _ _  F1@0.70 _ _ _  G1@0.70 _ _ _] }
            ",
            4.0,
        ),
        // --- KEYS, PADS & SYNTHS ---
        measure_instrument(
            "Rhodes Electric Piano",
            "Keyboards",
            r"
            bpm: 90
            root: C3
            scale: #major
            rhodes = PolySynth(voices: 6, waveform: #triangle, cutoff: 1.8khz, attack: 20ms, decay: 850ms, sustain: 0.60).tape(drive: 0.20, flutter: 0.06).reverb(room: 0.75, mix: 0.25)
            #part 2bars { rhodes [<F3 A3 C4 E4 G4>:8@0.70 <G3 B3 F4 A4 E5>:8@0.70 | <E3 G3 B3 D4>:8@0.70 <A3 C4 E4 G4 B4>:8@0.70] }
            ",
            4.0,
        ),
        measure_instrument(
            "Warm Analog Pad",
            "Synths",
            r"
            bpm: 90
            root: C3
            scale: #major
            pad = PolySynth(voices: 6, waveform: #sine, cutoff: 1.1khz, attack: 300ms, decay: 1.2s, sustain: 0.75).reverb(room: 0.80, mix: 0.30)
            #part 2bars { pad [<F3 A3 C4 E4 G4>:16@0.60 | <C3 E3 G3 B3 D4>:16@0.60] }
            ",
            4.0,
        ),
        measure_instrument(
            "Mellow Synth Lead",
            "Synths",
            r"
            bpm: 90
            root: C3
            scale: #major
            lead = PolySynth(voices: 4, waveform: #triangle, cutoff: 1.4khz, attack: 30ms, decay: 400ms, sustain: 0.55).lpf(1.6khz, res: 0.25, drive: 0.15, type: #ladder).delay(time: 3/16, feedback: 0.35, mix: 0.20)
            #part 2bars { lead [E4:4@0.68 G4:4@0.68 A4:4@0.68 C5:4@0.68 | D5:4@0.68 C5:4@0.68 A4:4@0.68 G4:4@0.68] }
            ",
            4.0,
        ),
        measure_instrument(
            "Vibraphone / Music Box",
            "Melodic Percussion",
            r"
            bpm: 90
            root: C3
            scale: #major
            vibes = PolySynth(voices: 4, waveform: #sine, cutoff: 2.2khz, attack: 15ms, decay: 450ms, sustain: 0.20).reverb(room: 0.80, mix: 0.30)
            #part 2bars { vibes [C5:8@0.55 E5:8@0.55 | G5:8@0.55 B5:8@0.55] }
            ",
            4.0,
        ),
        // --- ADVANCED SYNTHESIS ENGINES ---
        measure_instrument(
            "FM Synthesizer",
            "Synths",
            r"
            bpm: 90
            root: C3
            scale: #major
            fm = Fm(ratio: 2.0, index: 1.5, feedback: 0.1)
            #part 2bars { fm [C3:8@0.60 E3:8@0.60 | G3:8@0.60 B3:8@0.60] }
            ",
            4.0,
        ),
        measure_instrument(
            "Wavetable Synthesizer",
            "Synths",
            r"
            bpm: 90
            root: C3
            scale: #major
            wt = Wavetable(morph: 0.5, cutoff: 1.8khz)
            #part 2bars { wt [C3:8@0.60 G3:8@0.60 | C4:8@0.60 E4:8@0.60] }
            ",
            4.0,
        ),
        measure_instrument(
            "Modal Physical Resonator",
            "Acoustic / Physical",
            r"
            bpm: 90
            root: C3
            scale: #major
            modal = Modal(brightness: 0.6, damping: 0.4)
            #part 2bars { modal [C4:8@0.55 D4:8@0.55 | E4:8@0.55 G4:8@0.55] }
            ",
            4.0,
        ),
        measure_instrument(
            "Waveguide Physical String",
            "Acoustic / Physical",
            r"
            bpm: 90
            root: C3
            scale: #major
            wg = Waveguide(feedback: 0.95, damping: 0.4)
            #part 2bars { wg [C3:8@0.60 E3:8@0.60 | G3:8@0.60 B3:8@0.60] }
            ",
            4.0,
        ),
        measure_instrument(
            "Additive Synthesis",
            "Synths",
            r"
            bpm: 90
            root: C3
            scale: #major
            add = Additive(brightness: 0.6, attack: 20ms)
            #part 2bars { add [C4:8@0.55 E4:8@0.55 | G4:8@0.55 B4:8@0.55] }
            ",
            4.0,
        ),
    ];

    println!(
        "\n======================================================================================================="
    );
    println!("📊 COMPREHENSIVE AUDIO ENGINE & INSTRUMENT QUALITY AUDIT REPORT");
    println!(
        "======================================================================================================="
    );
    println!(
        "{:<28} | {:<18} | {:<7} | {:<8} | {:<8} | {:<8} | {:<10} | {:<10}",
        "Instrument / Module",
        "Category",
        "Amp",
        "RMS (dB)",
        "LUFS",
        "Crest dB",
        "Centroid",
        "Transients"
    );
    println!(
        "-------------------------------------------------------------------------------------------------------"
    );

    for a in &audits {
        println!(
            "{:<28} | {:<18} | {:<7.3} | {:<8.1} | {:<8.1} | {:<8.1} | {:<8.0} Hz | {:<10}",
            a.name,
            a.category,
            a.max_amp,
            a.rms_db,
            a.lufs,
            a.crest_db,
            a.centroid_hz,
            a.transients
        );

        assert_eq!(a.nan_inf_count, 0, "[{}] NaN/Inf samples detected!", a.name);
        assert!(
            a.max_amp > 0.01,
            "[{}] Instrument produced zero or inaudible output!",
            a.name
        );
        assert!(
            a.max_amp <= 1.05,
            "[{}] Instrument clipped excessively (amp={})!",
            a.name,
            a.max_amp
        );
        assert!(
            a.dc_offset < 0.05,
            "[{}] Excessive DC offset ({})!",
            a.name,
            a.dc_offset
        );
    }
    println!(
        "=======================================================================================================\n"
    );
}
