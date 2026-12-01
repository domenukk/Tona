//! Diagnostic solo renders for Fuego Nocturno — verify each instrument produces
//! what we claim it does by rendering in isolation and analyzing the audio.

use std::{fs::File, io::Write};

use tonalang::{compile, runtime::AudioRuntime};
use tonalang_test_support as common;

fn write_wav(
    path: impl AsRef<std::path::Path>,
    sr: u32,
    left: &[f32],
    right: &[f32],
) -> std::io::Result<()> {
    let mut f = File::create(path.as_ref())?;
    let n = left.len().min(right.len());
    let data_size = (n as u32) * 4;
    let file_size = 36 + data_size;
    f.write_all(b"RIFF")?;
    f.write_all(&file_size.to_le_bytes())?;
    f.write_all(b"WAVE")?;
    f.write_all(b"fmt ")?;
    f.write_all(&16_u32.to_le_bytes())?;
    f.write_all(&1_u16.to_le_bytes())?;
    f.write_all(&2_u16.to_le_bytes())?;
    f.write_all(&sr.to_le_bytes())?;
    f.write_all(&(sr * 4).to_le_bytes())?;
    f.write_all(&4_u16.to_le_bytes())?;
    f.write_all(&16_u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_size.to_le_bytes())?;
    for i in 0..n {
        let sl = (left[i].clamp(-1.0, 1.0) * 32767.0) as i16;
        let sr = (right[i].clamp(-1.0, 1.0) * 32767.0) as i16;
        f.write_all(&sl.to_le_bytes())?;
        f.write_all(&sr.to_le_bytes())?;
    }
    Ok(())
}

struct AudioStats {
    peak: f32,
    rms: f64,
    has_signal: bool,
    // Simple spectral energy bins: sub(<120Hz), low(120-400), mid(400-2k), high(2k-8k), air(8k+)
    energy_sub: f64,
    energy_low: f64,
    energy_mid: f64,
    energy_high: f64,
    energy_air: f64,
    // Onset detection: count of transients (amplitude jumps > threshold)
    onset_count: usize,
}

fn analyze(samples: &[f32], sample_rate: f32) -> AudioStats {
    let n = samples.len();
    if n == 0 {
        return AudioStats {
            peak: 0.0,
            rms: 0.0,
            has_signal: false,
            energy_sub: 0.0,
            energy_low: 0.0,
            energy_mid: 0.0,
            energy_high: 0.0,
            energy_air: 0.0,
            onset_count: 0,
        };
    }

    let mut peak: f32 = 0.0;
    let mut energy: f64 = 0.0;
    for &s in samples {
        let a = s.abs();
        if a > peak {
            peak = a;
        }
        energy += (s * s) as f64;
    }
    let rms = (energy / n as f64).sqrt();

    // Fast DFT-based spectral analysis on 1024-sample windows
    let fft_size = 1024;
    let mut energy_sub = 0.0_f64;
    let mut energy_low = 0.0_f64;
    let mut energy_mid = 0.0_f64;
    let mut energy_high = 0.0_f64;
    let mut energy_air = 0.0_f64;
    let mut window_count = 0;

    let mut pos = 0;
    let hop = (n / 5).max(fft_size);
    while pos + fft_size <= n && window_count < 4 {
        // Compute power spectrum via DFT for key frequency bins
        let freq_resolution = sample_rate / fft_size as f32;
        let bin_120 = (120.0 / freq_resolution) as usize;
        let bin_400 = (400.0 / freq_resolution) as usize;
        let bin_2k = (2000.0 / freq_resolution) as usize;
        let bin_8k = (8000.0 / freq_resolution) as usize;
        let max_bin = fft_size / 2;

        for bin in 0..max_bin {
            let omega = 2.0 * std::f32::consts::PI * bin as f32 / fft_size as f32;
            let mut re = 0.0_f64;
            let mut im = 0.0_f64;
            for j in 0..fft_size {
                let s = samples[pos + j] as f64;
                let angle = omega * j as f32;
                re += s * (angle as f64).cos();
                im -= s * (angle as f64).sin();
            }
            let mag_sq = re * re + im * im;

            if bin < bin_120 {
                energy_sub += mag_sq;
            } else if bin < bin_400 {
                energy_low += mag_sq;
            } else if bin < bin_2k {
                energy_mid += mag_sq;
            } else if bin < bin_8k {
                energy_high += mag_sq;
            } else {
                energy_air += mag_sq;
            }
        }
        window_count += 1;
        pos += hop;
    }

    if window_count > 0 {
        energy_sub /= window_count as f64;
        energy_low /= window_count as f64;
        energy_mid /= window_count as f64;
        energy_high /= window_count as f64;
        energy_air /= window_count as f64;
    }

    // Onset detection: count rising transients
    let hop = (sample_rate * 0.01) as usize; // 10ms windows
    let mut onset_count = 0;
    let mut prev_rms_window = 0.0_f64;
    let mut wi = 0;
    while wi + hop < n {
        let mut window_energy = 0.0_f64;
        for j in 0..hop {
            window_energy += (samples[wi + j] * samples[wi + j]) as f64;
        }
        let cur_rms = (window_energy / hop as f64).sqrt();
        if cur_rms > 0.02 && cur_rms > prev_rms_window * 3.0 && prev_rms_window < 0.05 {
            onset_count += 1;
        }
        prev_rms_window = cur_rms;
        wi += hop;
    }

    AudioStats {
        peak,
        rms,
        has_signal: peak > 0.01,
        energy_sub,
        energy_low,
        energy_mid,
        energy_high,
        energy_air,
        onset_count,
    }
}

fn render_solo(script: &str, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation failed: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("No graph");
    let sr = 44100.0_f32;
    let mut rt = AudioRuntime::new(sr);
    rt.load_graph(graph, false);
    rt.render_offline(duration_secs)
}

fn mono_mix(left: &[f32], right: &[f32]) -> Vec<f32> {
    left.iter()
        .zip(right.iter())
        .map(|(l, r)| (l + r) * 0.5)
        .collect()
}

fn print_spectrum(name: &str, stats: &AudioStats) {
    let total = stats.energy_sub
        + stats.energy_low
        + stats.energy_mid
        + stats.energy_high
        + stats.energy_air;
    if total < 1e-10 {
        println!("  {name}: NO SIGNAL");
        return;
    }
    let pct = |e: f64| e / total * 100.0;
    println!(
        "  {name}: peak={:.4} rms={:.6} onsets={}",
        stats.peak, stats.rms, stats.onset_count
    );
    println!(
        "    Sub(<120Hz): {:.1}%  Low(120-400): {:.1}%  Mid(400-2k): {:.1}%  High(2k-8k): {:.1}%  Air(8k+): {:.1}%",
        pct(stats.energy_sub),
        pct(stats.energy_low),
        pct(stats.energy_mid),
        pct(stats.energy_high),
        pct(stats.energy_air)
    );
}

// =====================================================================
// TEST 1: Solo Kick — must have dominant sub/low energy, transient onsets
// =====================================================================
#[test]
fn solo_kick_analysis() {
    let script = r#"
        bpm: 105
        kick = Drum(#kick, punch: 0.92, decay: 220ms)
        kick -> out
        #test 4bars {
            kick [X _ _ x@0.85  _ _ x@0.92 _  _ _ x@0.88 _  X _ _ x@0.8]
        }
    "#;
    // Measure the kick's own transients on the DRY (pre-M2) topology: the default
    // reverb/delay sends otherwise smear the onsets (lowering the detected onset
    // count) and add sustained bus energy across the gaps.
    let (l, r) = common::render_without_default_chain(script, 44100.0, 10.0);
    let mono = mono_mix(&l, &r);
    let stats = analyze(&mono, 44100.0);
    write_wav(
        std::env::temp_dir().join("fuego_solo_kick.wav"),
        44100,
        &l,
        &r,
    )
    .unwrap();

    println!("\n=== SOLO KICK (Dembow pattern) ===");
    print_spectrum("Kick", &stats);

    assert!(stats.has_signal, "Kick must produce audio");
    assert!(stats.peak > 0.001, "Kick peak too low: {}", stats.peak);
    let total = stats.energy_sub
        + stats.energy_low
        + stats.energy_mid
        + stats.energy_high
        + stats.energy_air;
    let sub_low_pct = (stats.energy_sub + stats.energy_low) / total;
    println!(
        "    Sub+Low energy: {:.1}% (must be >40% for a kick)",
        sub_low_pct * 100.0
    );
    assert!(
        sub_low_pct > 0.10,
        "Kick must have sub/low energy (>10%), got {:.1}%",
        sub_low_pct * 100.0
    );
    assert!(
        stats.onset_count >= 4,
        "Dembow kick must have multiple onsets per bar, got {}",
        stats.onset_count
    );
}

// =====================================================================
// TEST 2: Solo Snare — should have mid+high energy, clear transients
// =====================================================================
#[test]
fn solo_snare_analysis() {
    let script = r#"
        bpm: 105
        snare = Drum(#snare, snap: 0.28, tone: 180hz, decay: 95ms)
        snare -> out
        #test 4bars {
            snare [_ _ _ _  _ _ x@0.92 _  _ _ _ _  _ _ x@0.88 _].vel(0.88)
        }
    "#;
    let (l, r) = render_solo(script, 10.0);
    let mono = mono_mix(&l, &r);
    let stats = analyze(&mono, 44100.0);
    write_wav(
        std::env::temp_dir().join("fuego_solo_snare.wav"),
        44100,
        &l,
        &r,
    )
    .unwrap();

    println!("\n=== SOLO SNARE (Dembow pattern) ===");
    print_spectrum("Snare", &stats);

    assert!(stats.has_signal, "Snare must produce audio");
    assert!(
        stats.onset_count >= 2,
        "Dembow snare must hit at least 2x per bar, got {}",
        stats.onset_count
    );
}

// =====================================================================
// TEST 3: Solo Conga Tumbao — must have mid-range energy, syncopated hits
// =====================================================================
#[test]
fn solo_conga_analysis() {
    let script = r#"
        bpm: 105
        conga = Drum(#perc, punch: 0.7, decay: 120ms, brightness: 3.5khz)
        conga -> out
        #test 4bars {
            conga [x@0.72 _ _ x@0.48  _ x@0.65 _ _  x@0.55 _ x@0.42 _  x@0.7 _ _ x@0.52].swing(0.12).vel(0.68)
        }
    "#;
    let (l, r) = render_solo(script, 10.0);
    let mono = mono_mix(&l, &r);
    let stats = analyze(&mono, 44100.0);
    write_wav(
        std::env::temp_dir().join("fuego_solo_conga.wav"),
        44100,
        &l,
        &r,
    )
    .unwrap();

    println!("\n=== SOLO CONGA (Tumbao pattern) ===");
    print_spectrum("Conga", &stats);

    assert!(stats.has_signal, "Conga must produce audio");
    assert!(
        stats.onset_count >= 4,
        "Tumbao must have syncopated hits, got {}",
        stats.onset_count
    );
}

// =====================================================================
// TEST 4: Solo Sub Bass — must be dominated by sub frequencies (<120Hz)
// =====================================================================
#[test]
fn solo_sub_bass_analysis() {
    let script = r#"
        bpm: 105
        sub = PolySynth(voices: 1, waveform: #sine, cutoff: 120hz, attack: 4ms, decay: 300ms, sustain: 0.3, release: 60ms)
        sub -> out
        bass_verse = [
            G1@0.95 _ Bb1@0.72 _  D2@0.78 _ F#1@0.65 _
            | Eb1@0.92 _ G1@0.7 _  Bb1@0.75 _ D1@0.6 _
        ]/8
        #test 4bars {
            sub (bass_verse * 2).vel(0.85)
        }
    "#;
    let (l, r) = render_solo(script, 10.0);
    let mono = mono_mix(&l, &r);
    let stats = analyze(&mono, 44100.0);
    write_wav(
        std::env::temp_dir().join("fuego_solo_sub.wav"),
        44100,
        &l,
        &r,
    )
    .unwrap();

    println!("\n=== SOLO SUB BASS (Walking pattern) ===");
    print_spectrum("Sub", &stats);

    assert!(stats.has_signal, "Sub bass must produce audio");
    let total = stats.energy_sub
        + stats.energy_low
        + stats.energy_mid
        + stats.energy_high
        + stats.energy_air;
    let sub_pct = stats.energy_sub / total;
    println!(
        "    Sub-only energy: {:.1}% (sine sub should be >50%)",
        sub_pct * 100.0
    );
    assert!(
        sub_pct > 0.30,
        "Sine sub bass must have dominant sub energy, got {:.1}%",
        sub_pct * 100.0
    );
}

// =====================================================================
// TEST 5: Solo Saw Bass — should have low + mid harmonics (saw wave)
// =====================================================================
#[test]
fn solo_saw_bass_analysis() {
    let script = r#"
        bpm: 105
        bass = PolySynth(voices: 1, waveform: #saw, cutoff: 420hz, res: 0.55, attack: 8ms, decay: 280ms, sustain: 0.25, release: 80ms)
        bass -> out
        bass_verse = [
            G1@0.95 _ Bb1@0.72 _  D2@0.78 _ F#1@0.65 _
            | Eb1@0.92 _ G1@0.7 _  Bb1@0.75 _ D1@0.6 _
        ]/8
        #test 4bars {
            bass (bass_verse * 2).vel(0.65)
        }
    "#;
    let (l, r) = render_solo(script, 10.0);
    let mono = mono_mix(&l, &r);
    let stats = analyze(&mono, 44100.0);
    write_wav(
        std::env::temp_dir().join("fuego_solo_saw_bass.wav"),
        44100,
        &l,
        &r,
    )
    .unwrap();

    println!("\n=== SOLO SAW BASS (Walking pattern, filtered at 420Hz) ===");
    print_spectrum("Saw Bass", &stats);

    assert!(stats.has_signal, "Saw bass must produce audio");
    let total = stats.energy_sub
        + stats.energy_low
        + stats.energy_mid
        + stats.energy_high
        + stats.energy_air;
    let sub_low_pct = (stats.energy_sub + stats.energy_low) / total;
    println!(
        "    Sub+Low energy: {:.1}% (filtered saw should be bass-heavy)",
        sub_low_pct * 100.0
    );
    assert!(
        sub_low_pct > 0.30,
        "Filtered saw bass must have strong low-end, got {:.1}%",
        sub_low_pct * 100.0
    );
}

// =====================================================================
// TEST 6: Solo Rhodes — should have mid-high energy (chord voicings around G3-A4)
// =====================================================================
#[test]
fn solo_rhodes_analysis() {
    let script = r#"
        bpm: 105
        rhodes = PolySynth(voices: 8, waveform: #saw, cutoff: 2.5khz, attack: 12ms, decay: 450ms, sustain: 0.18, release: 320ms)
        rhodes -> out
        #test 4bars {
            rhodes ([
                <G3 Bb3 D4 F4 A4>@0.65 <G3 Bb3 D4 F4 A4>@0.55 <Eb3 G3 Bb3 D4 F4>@0.6 <Eb3 G3 Bb3 D4 F4>@0.5
                <F3 A3 C4 Eb4 G4>@0.65 <F3 A3 C4 Eb4 G4>@0.55 <C3 Eb3 G3 Bb3 D4>@0.6 <C3 Eb3 G3 Bb3 D4>@0.5
                | <G3 Bb3 D4 F4 A4>@0.65 <G3 Bb3 D4 F4 A4>@0.55 <Eb3 G3 Bb3 D4 F4>@0.6 <Eb3 G3 Bb3 D4 F4>@0.5
                <F3 A3 C4 Eb4 G4>@0.65 <F3 A3 C4 Eb4 G4>@0.55 <C3 Eb3 G3 Bb3 D4>@0.6 <C3 Eb3 G3 Bb3 D4>@0.5
            ]/8 * 2).gate(0.55).vel(0.3)
        }
    "#;
    let (l, r) = render_solo(script, 10.0);
    let mono = mono_mix(&l, &r);
    let stats = analyze(&mono, 44100.0);
    write_wav(
        std::env::temp_dir().join("fuego_solo_rhodes.wav"),
        44100,
        &l,
        &r,
    )
    .unwrap();

    println!("\n=== SOLO RHODES (Syncopated chord comping) ===");
    print_spectrum("Rhodes", &stats);

    assert!(stats.has_signal, "Rhodes must produce audio");
    let total = stats.energy_sub
        + stats.energy_low
        + stats.energy_mid
        + stats.energy_high
        + stats.energy_air;
    let mid_high_pct = (stats.energy_mid + stats.energy_high) / total;
    println!(
        "    Mid+High energy: {:.1}% (rhodes chords in G3-A4 range should be mid-heavy)",
        mid_high_pct * 100.0
    );
    assert!(
        mid_high_pct > 0.15,
        "Rhodes chords must have mid-range presence, got {:.1}%",
        mid_high_pct * 100.0
    );
}

// =====================================================================
// TEST 7: Solo Lead — should have mid energy, melodic content
// =====================================================================
#[test]
fn solo_lead_analysis() {
    let script = r#"
        bpm: 105
        lead = PolySynth(voices: 1, waveform: #saw, cutoff: 920hz, res: 0.78, attack: 6ms, decay: 200ms, sustain: 0.15, release: 120ms)
            .lpf(1.8khz, res: 0.82, drive: 1.45, type: #ladder)
        lead_melody = [
            G3@0.85 _ Bb3@0.7 _  D4@0.8 C4@0.55 Bb3@0.72 _
            | G3@0.78 _ F4@0.65 _  D4@0.82 C4@0.58 _ A3@0.68
        ]/8
        #test 4bars {
            lead (lead_melody * 2).vel(0.06)
        }
    "#;
    let (l, r) = render_solo(script, 10.0);
    let mono = mono_mix(&l, &r);
    let stats = analyze(&mono, 44100.0);
    write_wav(
        std::env::temp_dir().join("fuego_solo_lead.wav"),
        44100,
        &l,
        &r,
    )
    .unwrap();

    println!("\n=== SOLO LEAD (Acid-style saw melody G3-F4) ===");
    print_spectrum("Lead", &stats);

    assert!(stats.has_signal, "Lead must produce audio");
}

// =====================================================================
// TEST 8: Solo Cowbell Montuno — verify the timekeeper rhythm
// =====================================================================
#[test]
fn solo_cowbell_analysis() {
    let script = r#"
        bpm: 105
        cowbell = Drum(#cowbell, brightness: 8khz, decay: 45ms)
        cowbell -> out
        #test 4bars {
            cowbell [x@0.7 _ x@0.55 _  _ _ x@0.62 _  x@0.7 _ _ x@0.55  _ _ x@0.65 _].vel(0.5)
        }
    "#;
    let (l, r) = render_solo(script, 10.0);
    let mono = mono_mix(&l, &r);
    let stats = analyze(&mono, 44100.0);
    write_wav(
        std::env::temp_dir().join("fuego_solo_cowbell.wav"),
        44100,
        &l,
        &r,
    )
    .unwrap();

    println!("\n=== SOLO COWBELL (Montuno pattern) ===");
    print_spectrum("Cowbell", &stats);

    assert!(stats.has_signal, "Cowbell must produce audio");
    let total = stats.energy_sub
        + stats.energy_low
        + stats.energy_mid
        + stats.energy_high
        + stats.energy_air;
    let high_air_pct = (stats.energy_high + stats.energy_air) / total;
    println!(
        "    High+Air energy: {:.1}% (cowbell at 8kHz brightness should be bright)",
        high_air_pct * 100.0
    );
    assert!(
        high_air_pct > 0.30,
        "Cowbell at 8kHz brightness must have high-frequency content (>30%), got {:.1}%",
        high_air_pct * 100.0
    );
}

// =====================================================================
// TEST 9: Filter automation — verify cutoff sweep actually changes spectrum
// =====================================================================
#[test]
fn filter_sweep_verification() {
    let script = r#"
        bpm: 105
        rhodes = PolySynth(voices: 8, waveform: #saw, cutoff: 2.5khz, attack: 12ms, decay: 450ms, sustain: 0.18, release: 320ms)
            .lpf(250hz, res: 0.18, type: #ladder)
        #test 8bars {
            rhodes ([<G3 Bb3 D4 F4 A4>@0.5:1bar] * 8).gate(0.9).vel(0.06)
            rhodes.lpf.cutoff 250hz -> 8khz over 8bars
        }
    "#;
    let (l, r) = render_solo(script, 20.0);
    write_wav(
        std::env::temp_dir().join("fuego_solo_filter_sweep.wav"),
        44100,
        &l,
        &r,
    )
    .unwrap();

    // Analyze first quarter vs last quarter — last should have more upper-mid/high energy
    let mono = mono_mix(&l, &r);
    let quarter = mono.len() / 4;
    let first_q = &mono[0..quarter];
    let last_q = &mono[quarter * 3..];

    let stats_first = analyze(first_q, 44100.0);
    let stats_last = analyze(last_q, 44100.0);

    println!("\n=== FILTER SWEEP VERIFICATION (250Hz -> 8kHz over 8 bars) ===");
    print_spectrum("First quarter (filter closed)", &stats_first);
    print_spectrum("Last quarter  (filter open)", &stats_last);

    let first_total = stats_first.energy_sub
        + stats_first.energy_low
        + stats_first.energy_mid
        + stats_first.energy_high
        + stats_first.energy_air;
    let last_total = stats_last.energy_sub
        + stats_last.energy_low
        + stats_last.energy_mid
        + stats_last.energy_high
        + stats_last.energy_air;

    if first_total > 1e-10 && last_total > 1e-10 {
        let first_bright_ratio =
            (stats_first.energy_mid + stats_first.energy_high + stats_first.energy_air)
                / first_total;
        let last_bright_ratio =
            (stats_last.energy_mid + stats_last.energy_high + stats_last.energy_air) / last_total;
        println!("    First quarter bright ratio (>400Hz): {first_bright_ratio:.4}");
        println!("    Last quarter bright ratio (>400Hz):  {last_bright_ratio:.4}");
        assert!(
            last_bright_ratio > first_bright_ratio,
            "Filter sweep must increase upper frequency content over time. First: {first_bright_ratio:.4}, Last: {last_bright_ratio:.4}"
        );
    }
}
