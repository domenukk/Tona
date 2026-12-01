use std::{fs::File, io::Write};

use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};

fn write_wav(path: &str, sample_rate: u32, left: &[f32], right: &[f32]) -> std::io::Result<()> {
    let mut file = File::create(path)?;
    let num_samples = left.len().min(right.len());
    let num_channels: u16 = 2;
    let bits_per_sample: u16 = 16;
    let byte_rate = sample_rate * (num_channels as u32) * (bits_per_sample as u32 / 8);
    let block_align = num_channels * (bits_per_sample / 8);
    let data_chunk_size = (num_samples as u32) * (num_channels as u32) * 2;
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

fn render_and_diagnose(name: &str, script: &str, duration_secs: f32) -> (f32, f32, f32, usize) {
    let compile_res = compile(script);
    assert!(
        compile_res.diagnostics.is_empty(),
        "[{name}] Compile diagnostics: {:?}",
        compile_res.diagnostics
    );
    let graph = compile_res.graph.expect("Valid compiled graph");
    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph.clone(), false);

    let (left, right) = runtime.render_offline(duration_secs);
    let scratch_dir =
        std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("solo_diagnostic_test_scratch");
    std::fs::create_dir_all(&scratch_dir).expect("create solo_diagnostic_test_scratch");
    let wav_path = scratch_dir.join(format!("solo_{name}.wav"));
    let wav_path_str = wav_path.to_str().expect("UTF-8 scratch path");
    write_wav(wav_path_str, sample_rate as u32, &left, &right).expect("WAV write");

    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, graph.bpm);

    let max_amp = left
        .iter()
        .chain(right.iter())
        .fold(0.0_f32, |m, &x| m.max(x.abs()));
    assert!(max_amp > 0.001, "[{name}] expected audible output");

    println!(
        "[{name}] Amp: {:.4}, LUFS: {:.2}, Crest: {:.2} dB, Transients: {} (Saved to {})",
        max_amp,
        report.integrated_lufs,
        report.crest_factor_db,
        report.detected_transients_count,
        wav_path_str
    );
    std::fs::remove_file(&wav_path).expect("cleanup scratch WAV");

    (
        max_amp,
        report.integrated_lufs,
        report.crest_factor_db,
        report.detected_transients_count,
    )
}

#[test]
fn test_solo_all_instruments() {
    println!("\n==========================================");
    println!("SOLO DIAGNOSTIC SUITE: Testing Each Instrument");
    println!("==========================================");

    // 1. Kick
    render_and_diagnose(
        "kick",
        r"
        bpm: 132
        kick = Drum(#kick, punch: 0.9)
        kick -> out
        #main 4bars {
            kick.four()
        }
        ",
        8.0,
    );

    // 2. Snare
    render_and_diagnose(
        "snare",
        r"
        bpm: 132
        snare = Drum(#snare, snap: 0.9)
        snare -> out
        #main 4bars {
            snare.backbeat()
        }
        ",
        8.0,
    );

    // 3. Closed Hat
    render_and_diagnose(
        "hat_c",
        r"
        bpm: 132
        hat_c = Drum(#hat_closed, decay: 50ms)
        hat_c -> out
        #main 4bars {
            hat_c [x x x x  x x x x  x x x x  x x x x]
        }
        ",
        8.0,
    );

    // 4. Open Hat
    render_and_diagnose(
        "hat_o",
        r"
        bpm: 132
        hat_o = Drum(#hat_open, decay: 220ms)
        hat_o -> out
        #main 4bars {
            hat_o.offbeat()
        }
        ",
        8.0,
    );

    // 5. Clap
    render_and_diagnose(
        "clap",
        r"
        bpm: 132
        clap = Drum(#clap, spread: 0.7)
        clap -> out
        #main 4bars {
            clap.backbeat()
        }
        ",
        8.0,
    );

    // 6. Sub Bass
    render_and_diagnose(
        "sub_bass",
        r"
        bpm: 132
        root: Eb1
        scale: #minor
        sub_bass = Synth(waveform: #sine, sub: 0.95, cutoff: 120hz)
        sub_bass -> out
        bass_riff = [Eb1:4 Eb1:4 Gb1:4 Eb1:4 | Bb1:4 Eb1:4 Db1:4 Eb1:4]
        #main 4bars {
            sub_bass bass_riff
        }
        ",
        8.0,
    );

    // 7. Acid Synth
    render_and_diagnose(
        "acid_synth",
        r"
        bpm: 132
        root: Eb1
        scale: #minor
        acid_synth = PolySynth(waveform: #saw, res: 0.78, attack: 5ms, decay: 180ms)
        acid_synth -> out
        acid_lead = [Eb2:4 Gb2:4 Bb2:4 Db3:4 | Eb3:4 Db3:4 Bb2:4 Gb2:4 | F2:4 Ab2:4 C3:4 Eb3:4 | F3:4 Eb3:4 C3:4 Ab2:4]
        #main 4bars {
            acid_synth acid_lead
        }
        ",
        8.0,
    );

    // 8. Synth Pad
    render_and_diagnose(
        "synth_pad",
        r"
        bpm: 132
        root: Eb1
        scale: #minor
        synth_pad = PolySynth(waveform: #saw, waveform_secondary: #pulse, attack: 350ms, release: 1.2s).chorus(0.65hz)
        synth_pad -> out
        pad_chords = [Ebm9:1bar Dbmaj7:1bar Bbm7:1bar Gbmaj7:1bar].vel(0.85)
        #main 4bars {
            synth_pad pad_chords
        }
        ",
        8.0,
    );

    // 9. Lead Synth
    render_and_diagnose(
        "lead_synth",
        r"
        bpm: 132
        root: Eb1
        scale: #minor
        lead_synth = PolySynth(waveform: #saw, res: 0.65, attack: 10ms, decay: 250ms)
        lead_synth -> out
        soaring_lead = [Eb3:8 Gb3:8 | Bb3:8 Db4:8 | Eb4:8 Db4:8 | Bb3:8 Gb3:8]
        #main 4bars {
            lead_synth soaring_lead
        }
        ",
        8.0,
    );
}
