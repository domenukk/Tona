//! Instrument-Level Measurement and Diagnostic Audit for Slavic `EuroMir` / Vitaly Grachev (Vitas) Maximum Rapture Composition.

use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};

struct InstrumentAudit {
    name: String,
    peak_db: f32,
    rms_db: f32,
    lufs: f32,
    crest_db: f32,
    centroid_hz: f32,
    transients: usize,
    clipping_samples: usize,
    dc_offset: f32,
}

fn measure_track(name: &str, script: &str, dur_secs: f32) -> InstrumentAudit {
    let compile_res = compile(script);
    assert!(
        compile_res.diagnostics.is_empty(),
        "[{name}] Compilation failed: {:?}",
        compile_res.diagnostics
    );
    let graph = compile_res.graph.expect("Compiled audio graph");
    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph.clone(), false);

    let (left, right) = runtime.render_offline(dur_secs);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, graph.bpm);

    InstrumentAudit {
        name: name.to_string(),
        peak_db: report.peak_db_l.max(report.peak_db_r),
        rms_db: f32::midpoint(report.rms_db_l, report.rms_db_r),
        lufs: report.integrated_lufs,
        crest_db: report.crest_factor_db,
        centroid_hz: report.spectral_centroid_hz,
        transients: report.detected_transients_count,
        clipping_samples: report.clipping_samples_count,
        dc_offset: report.dc_offset_l.abs().max(report.dc_offset_r.abs()),
    }
}

#[test]
fn test_audit_all_slavic_euromir_instruments() {
    let audits = vec![
        // 1. Kick 909 Punch (Tight, punchy, no pitched sub dunk)
        measure_track(
            "Kick (909 Snap & Punch)",
            r"
            bpm: 142
            kick = Drum(#kick, punch: 0.98, decay: 240ms, snap: 0.88)
            kick -> out
            #test 4bars {
                kick [X _ _ _  x@0.95 _ _ _  x@0.98 _ _ _  x@0.94 _ _ _]
            }
            ",
            4.0,
        ),
        // 2. Percussion: Clap, Snare, Hi-Hats, Ride, Crash
        measure_track(
            "Clap (Stereo Spread + Reverb)",
            r"
            bpm: 142
            clap = Drum(#clap, spread: 0.85, decay: 220ms, gain: 1.02)
            drum_reverb = Reverb(decay: 0.7, damp: 0.3, mix: 0.22)
            clap -> drum_reverb -> out
            #test 4bars {
                clap [_ _ _ _  x@0.98 _ _ _  _ _ _ _  x@0.96 _ _ _]
            }
            ",
            4.0,
        ),
        measure_track(
            "Snare (Backbeat Snap + Reverb)",
            r"
            bpm: 142
            snare = Drum(#snare, snap: 0.92, tone: 220hz, decay: 190ms, gain: 1.04)
            drum_reverb = Reverb(decay: 0.7, damp: 0.3, mix: 0.22)
            snare -> drum_reverb -> out
            #test 4bars {
                snare [_ _ _ _  x@0.95 _ _ _  _ _ _ _  x@0.96 _ _ _]
            }
            ",
            4.0,
        ),
        measure_track(
            "Closed Hat (16th Drive)",
            r"
            bpm: 142
            hat_c = Drum(#hat_closed, brightness: 10.5khz, decay: 45ms, gain: 1.1)
            hat_c -> out
            #test 4bars {
                hat_c [x@0.82 x@0.45 x@0.7 x@0.4  x@0.8 x@0.48 x@0.72 x@0.42  x@0.82 x@0.45 x@0.68 x@0.4  x@0.85 x@0.5 x@0.75 x@0.45]
            }
            ",
            4.0,
        ),
        measure_track(
            "Open Hat (Offbeat Air)",
            r"
            bpm: 142
            hat_o = Drum(#hat_open, brightness: 9.8khz, decay: 280ms, gain: 0.98)
            hat_o -> out
            #test 4bars {
                hat_o [_ _ x@0.95 _  _ _ X _  _ _ x@0.95 _  _ _ X _]
            }
            ",
            4.0,
        ),
        measure_track(
            "Ride Cymbal (Chorus Drive)",
            r"
            bpm: 142
            ride = Drum(#ride, brightness: 12khz, decay: 520ms, gain: 1.13)
            ride -> out
            #test 4bars {
                ride [x@0.85 _ x@0.68 _  x@0.78 _ x@0.7 _  x@0.88 _ x@0.65 _  x@0.8 _ x@0.72 _]
            }
            ",
            4.0,
        ),
        // 3. Bass & Sub Foundation
        measure_track(
            "Sub Bass (Triangle Foundation)",
            r"
            bpm: 142
            sub_bass = PolySynth(voices: 2, waveform: #triangle, cutoff: 220hz, res: 0.15, attack: 3ms, decay: 140ms, sustain: 0.7, release: 30ms, gain: 1.05)
            sub_filter = LadderFilter(cutoff: 250hz, res: 0.2, drive: 1.1)
            sub_bass -> sub_filter -> out
            #test 4bars {
                sub_bass [D1@0.95 D1@0.85 D1@0.9 D1@0.85  D1@0.95 D1@0.85 F1@0.9 D1@0.85]
            }
            ",
            4.0,
        ),
        measure_track(
            "Rolling Slavic Bass (Moog Drive)",
            r"
            bpm: 142
            slavic_bass = PolySynth(voices: 4, waveform: #saw, cutoff: 750hz, res: 0.45, attack: 2ms, decay: 130ms, sustain: 0.35, release: 25ms, gain: 1.02)
            bass_filter = LadderFilter(cutoff: 950hz, res: 0.5, drive: 1.25)
            slavic_bass -> bass_filter -> out
            #test 4bars {
                slavic_bass [_ D2@0.92 D1@0.98 D2@0.88  _ D2@0.92 F2@0.95 D2@0.88  _ D2@0.92 D1@0.98 D2@0.88  _ F2@0.92 E2@0.9 D2@0.88]
            }
            ",
            4.0,
        ),
        // 4. Russian Folk & Estrada Instruments
        measure_track(
            "Russian Bayan Accordion (Chorus)",
            r"
            bpm: 142
            bayan_synth = PolySynth(voices: 8, waveform: #saw, timbre: 0.5, cutoff: 4.5khz, res: 0.25, attack: 6ms, decay: 320ms, sustain: 0.55, release: 150ms)
            bayan_filter = LadderFilter(cutoff: 5.5khz, res: 0.28, drive: 1.15)
            bayan_chorus = Chorus(rate: 1.2hz, depth: 0.55, mix: 0.42)
            bayan_synth -> bayan_filter -> bayan_chorus -> out
            #test 4bars {
                bayan_synth [_ <D4 F4 A4>@1 _ <D4 F4 A4>@0.9  _ <D4 F4 A4>@1 _ <D4 F4 A4>@0.92] * 8
            }
            ",
            4.0,
        ),
        measure_track(
            "Russian Balalaika Tremolo Pluck",
            r"
            bpm: 142
            balalaika = PolySynth(voices: 8, waveform: #pluck, timbre: 0.72, cutoff: 8.5khz, res: 0.35, attack: 1ms, decay: 190ms, sustain: 0.2, release: 100ms, gain: 0.98)
            bala_filter = LadderFilter(cutoff: 9khz, res: 0.3, drive: 1.1)
            bala_delay = PingPongDelay(time: 158ms, feedback: 0.38, mix: 0.3)
            balalaika -> bala_filter -> bala_delay -> out
            #test 4bars {
                balalaika [D5@0.8 F5@0.76 A5@0.85 D5@0.94  A5@0.8 F5@0.76 D5@0.82 F5@0.79  A5@0.85 Bb5@0.94 C#6@1 Bb5@0.89  A5@0.82 F5@0.79 E5@0.76 D5@0.8] * 4
            }
            ",
            4.0,
        ),
        measure_track(
            "Soviet Estrada Brass Fanfare",
            r"
            bpm: 142
            estrada_brass = PolySynth(voices: 8, waveform: #saw, timbre: 0.6, cutoff: 4.8khz, res: 0.28, attack: 10ms, decay: 320ms, sustain: 0.68, release: 200ms, gain: 0.98)
            brass_filter = LadderFilter(cutoff: 5.2khz, res: 0.3, drive: 1.2)
            estrada_brass -> brass_filter -> out
            #test 4bars {
                estrada_brass [_ _ <D4 F4 A4>@0.88 _  _ <D4 F4 A4>@0.79 <D4 F4 A4>@0.92 _  <D4 F4 A4>@0.88 _ <F4 A4 D5>@0.96 _  <E4 G4 C#5>@0.92 _ <D4 F4 A4>@1 _] * 4
            }
            ",
            4.0,
        ),
        measure_track(
            "Slavic Operatic Choir",
            r"
            bpm: 142
            slavic_choir = PolySynth(voices: 8, waveform: #pad, timbre: 0.38, cutoff: 3.8khz, attack: 400ms, decay: 1.4s, sustain: 0.85, release: 1.2s)
            choir_space = Reverb(decay: 0.94, damp: 0.18, mix: 0.48)
            slavic_choir -> choir_space -> out
            #test 4bars {
                slavic_choir [<D3 F3 A3 D4 F4>:1bar <G2 Bb2 D3 G3 Bb3>:1bar <C3 E3 G3 C4 E4>:1bar <A2 C#3 E3 G3 A3>:1bar].gate(0.95).vel(0.95)
            }
            ",
            4.0,
        ),
        // 5. Vitaly Grachev (Vitas) Vocals (Warm, rich, heroic, no squeaks)
        measure_track(
            "Vitaly Grachev 7th Element Vocal (Warm Heroic)",
            r"
            bpm: 142
            vitas_vocal = PolySynth(voices: 6, waveform: #saw, timbre: 0.48, cutoff: 4.2khz, res: 0.22, attack: 12ms, decay: 260ms, sustain: 0.88, release: 220ms, gain: 0.98)
            vocal_filter = LadderFilter(cutoff: 5khz, res: 0.25, drive: 1.15)
            vocal_chorus = Chorus(rate: 0.85hz, depth: 0.55, mix: 0.4)
            vocal_delay = PingPongDelay(time: 211ms, feedback: 0.42, mix: 0.38)
            vocal_hall = Reverb(decay: 0.9, damp: 0.15, mix: 0.45, shimmer: 0.4)
            vitas_vocal -> vocal_filter -> vocal_chorus -> vocal_delay -> vocal_hall -> out
            #test 4bars {
                vitas_vocal [A4@0.88 A4@0.74 A4@0.84 A4@0.72  F4@0.78 A4@0.76 D5@0.96 _  D5@0.92 D5@0.74 D5@0.86 D5@0.72  F5@1 _ E5@0.9 _] * 4
            }
            ",
            4.0,
        ),
        measure_track(
            "Vitaly Grachev Whistle (Celestial Reverb)",
            r"
            bpm: 142
            vitas_whistle = PolySynth(voices: 4, waveform: #sine, cutoff: 8khz, res: 0.15, attack: 25ms, decay: 300ms, sustain: 0.9, release: 260ms, gain: 0.98)
            whistle_space = Reverb(decay: 0.95, damp: 0.1, mix: 0.55, shimmer: 0.65)
            vitas_whistle -> whistle_space -> out
            #test 4bars {
                vitas_whistle [D5@0.89 _ F5@0.93 _  A5@1 _ F5@0.89 _  E5@0.85 _ D5@0.81 _  C#6@0.85 _ D5@0.89 _] * 4
            }
            ",
            4.0,
        ),
        // 6. EuroMir Supersaw Anthem & Cosmic Arp
        measure_track(
            "EuroMir Supersaw Anthem Lead",
            r"
            bpm: 142
            euromir_lead = PolySynth(voices: 8, waveform: #saw, timbre: 0.6, cutoff: 7.5khz, res: 0.3, attack: 5ms, decay: 260ms, sustain: 0.82, release: 180ms, gain: 0.98)
            euromir_filter = LadderFilter(cutoff: 8.5khz, res: 0.35, drive: 1.2)
            euromir_delay = PingPongDelay(time: 317ms, feedback: 0.42, mix: 0.35)
            euromir_hall = Reverb(decay: 0.88, damp: 0.2, mix: 0.4, shimmer: 0.5)
            euromir_lead -> euromir_filter -> euromir_delay -> euromir_hall -> out
            #test 4bars {
                euromir_lead [D4@0.86 D4@0.74 F4@0.82 A4@0.88  D5@0.95 _ C5@0.86 A4@0.8  F4@0.82 _ A4@0.86 D5@0.94  F5@1 _ E5@0.9 _] * 4
            }
            ",
            4.0,
        ),
        measure_track(
            "Cosmic Arpeggiator (3 Octaves)",
            r"
            bpm: 142
            cosmic_arp = PolySynth(voices: 8, waveform: #saw, timbre: 0.48, cutoff: 8khz, res: 0.35, attack: 2ms, decay: 110ms, sustain: 0.15, release: 80ms, gain: 1.45)
            arp_filter = LadderFilter(cutoff: 9khz, res: 0.32, drive: 1.1)
            arp_delay = PingPongDelay(time: 158ms, feedback: 0.4, mix: 0.3)
            cosmic_arp -> arp_filter -> arp_delay -> out
            #test 4bars {
                cosmic_arp.arp(Dm, 1/16, mode: #updown, octaves: 3)
            }
            ",
            4.0,
        ),
    ];

    println!(
        "\n========================================================================================================="
    );
    println!(
        "  SLAVIC EUROMIR & VITALY GRACHEV (VITAS) MAXIMUM RAPTURE INSTRUMENT MEASUREMENT & AUDIT REPORT"
    );
    println!(
        "========================================================================================================="
    );
    println!(
        "{:<45} | {:>8} | {:>8} | {:>8} | {:>8} | {:>10} | {:>6} | {:>5}",
        "Instrument Voice", "Peak(dB)", "RMS(dB)", "LUFS", "Crest", "Centroid", "Trans", "Clip"
    );
    println!(
        "---------------------------------------------------------------------------------------------------------"
    );

    for a in &audits {
        println!(
            "{:<45} | {:>8.2} | {:>8.2} | {:>8.2} | {:>8.2} | {:>8.1}Hz | {:>6} | {:>5}",
            a.name,
            a.peak_db,
            a.rms_db,
            a.lufs,
            a.crest_db,
            a.centroid_hz,
            a.transients,
            a.clipping_samples
        );

        assert_eq!(a.clipping_samples, 0, "[{}] Clipping detected!", a.name);
        assert!(
            a.peak_db > -40.0,
            "[{}] Audio too quiet / silent: {:.2} dB",
            a.name,
            a.peak_db
        );
        assert!(
            a.peak_db <= 0.05,
            "[{}] Exceeds full scale: {:.2} dB",
            a.name,
            a.peak_db
        );
        assert!(
            a.dc_offset < 0.01,
            "[{}] DC offset detected: {:.5}",
            a.name,
            a.dc_offset
        );
    }
    println!(
        "=========================================================================================================\n"
    );
}
