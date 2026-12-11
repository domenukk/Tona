---
name: audio_analysis_qa
description: Objective audio QA, EBU R128 LUFS metering, Sinc 4x True Peak estimation, mix topology linting, and automated Rust test assertions for Tona renders. Use when running scripts/analyze_audio.py, tona-render --listen, scripts/listen_critic.py, lint_graph, or writing Rust audio regression tests. Don't use for iterative creative mastering fixes (use audio_mastering) or writing new .tona compositions (use tona or tona_composition).
---

# Audio Quality Assurance & Verification

This skill covers objective audio quality testing, acoustic metering standards, and graph topology linting in Tona.

---

## 1. Quality Standards & Metrics

Tona measures audio renders against concrete, objective physical criteria:

| Metric                         |     Target (Club Master)     |      Target (Streaming)      |        Defect Threshold         | Description                                                                                       |
| :----------------------------- | :--------------------------: | :--------------------------: | :-----------------------------: | :------------------------------------------------------------------------------------------------ |
| **True Peak**                  |    $\le -0.5\text{ dBTP}$    |    $\le -1.0\text{ dBTP}$    |      $> 0.00\text{ dBTP}$       | Inter-sample peak measured via 4x oversampled sinc interpolation.                                 |
| **Integrated Loudness**        | $-8.0\text{ to }-11.0$ LUFS  | $-13.0\text{ to }-15.0$ LUFS |    $<-32.0$ or $>-4.0$ LUFS     | EBU R128 / ITU-R BS.1770 K-weighted gated loudness.                                               |
| **Crest Factor**               | $8.0\text{–}14.0\text{ dB}$  | $10.0\text{–}18.0\text{ dB}$ |        $< 3.0\text{ dB}$        | Dynamic punch (Peak dBFS minus RMS dBFS). Lower than 3 dB indicates squashed dynamics.            |
| **Phase Correlation ($\rho$)** |         $\ge +0.40$          |         $\ge +0.20$          |            $< 0.00$             | Left/Right channel cross-correlation. Negative values cause destructive mono cancellation.        |
| **DC Offset**                  |       $\approx 0.000$        |       $\approx 0.000$        | $\lvert\text{DC}\rvert > 0.010$ | Signal baseline offset from 0.0. Consumes headroom without acoustic energy.                       |
| **Discontinuities**            |       $0.00\text{ /s}$       |       $0.00\text{ /s}$       |       $> 1.00\text{ /s}$        | Rate of sample steps exceeding $0.55$, causing audible clicks and pops.                           |
| **Missing Fundamental Ratio**  |          $\ge 0.35$          |          $\ge 0.30$          |       advisory ($< 0.22$)       | Low-mid energy ($100\text{–}350\text{ Hz}$) vs sub ($20\text{–}60\text{ Hz}$) for small speakers. |
| **1-8 kHz slope**              | $-5.5\text{ .. }+1.5$ dB/oct | $-5.0\text{ .. }+1.5$ dB/oct |       advisory (`tonal:`)       | Octave-band tilt vs pink noise (0 = pink). Below = dull, above = harsh.                           |
| **Low-mid excess**             |         $\le 6.5$ dB         |         $\le 6.0$ dB         |       advisory (`tonal:`)       | Mean 250/500 Hz minus mean 1/2 kHz octave bands (mud).                                            |
| **Air (16 kHz vs 1 kHz)**      |         $\ge -30$ dB         |         $\ge -28$ dB         |       advisory (`tonal:`)       | Missing top end.                                                                                  |
| **Small-speaker crest**        |         $\le 18$ dB          |         $\le 18$ dB          |      advisory (`device:`)       | Crest on the loudest 8 s through laptop/phone simulation; higher = only clicks survive.           |
| **Hidden Limiter Load**        |      $< 3.0\text{ dB}$       |      $< 2.0\text{ dB}$       | $\ge 4.0\text{ dB}$ (crunched)  | `AudioAnalyzer::measure_limiter_load_db` (`0 dB` vs `-6 dB` pre-master trim with `loudness_off`). |

Hygiene passing (no clipping, clicks, DC) is a hard requirement. Device translation and tonal balance notes from `--device-check` are **advisories** that require musical judgment and listening (`tona-render --listen <DIR>` and `scripts/listen_critic.py`), not numbers to chase mechanically — never carve stacked `2.5–3.3 kHz` enclosure notches (`W013`) or chain serial brickwall limiters (`W012`) to game small-speaker crest advisories. When transparent mastering without automatic loudness pumping or tonal EQ coloring is desired, declare `master = MasterBus(preset: #transparent)`. See `skills/audio_mastering/SKILL.md` for how to diagnose and address each finding.

---

## 2. Using `scripts/analyze_audio.py`, `tona-render --listen`, and `scripts/listen_critic.py`

Analyze rendered WAV files and compositions from the command line:

```bash
# 1. Hygiene-only analysis:
python3 scripts/analyze_audio.py render.wav

# 2. Hygiene gate + tonal balance & device translation advisories:
python3 scripts/analyze_audio.py render.wav --device-check --target auto

# 3. Mobile phone speaker and mono downmix audit:
python3 scripts/analyze_audio.py render.wav --device-check --target mobile

# 3b. Genre-aware gate (same aliases as the Tona `mastering:` directive and `tona-render --target`):
python3 scripts/analyze_audio.py render.wav --device-check --target vaporwave

# 4. Output machine-readable JSON:
python3 scripts/analyze_audio.py render.wav --device-check --json --out report.json

# 5. Per-section & mute-one part balance listening report + PNG charts + section clips (.flac default; .mp3 with --features mp3):
./target/release/tona-render song.tona --listen /tmp/listen_song

# 6. Counterbalanced audio critic V2 (two-sided --control and -18 LUFS matching are default-on):
python3 scripts/listen_critic.py inventory /tmp/listen_song/sections/05_chorus_1.mp3
python3 scripts/listen_critic.py ab /tmp/before.wav /tmp/after.wav
```

### Exit Codes (`scripts/analyze_audio.py`)

- `0`: `VERDICT: OK`. All technical hygiene checks passed. Device, tonal and artifact notes are printed under `ADVISORIES` and never change the exit code.
- `1`: `VERDICT: DEFECTS FOUND`. Technical hygiene fault found (empty, silent, clipping, true peak above 0 dBTP, DC offset, clicks, isolated clicks, zipper stepping, negative phase, squashed dynamics, mostly silent).
- `2`: File I/O or decode error.

The Rust `tona-render --analyze` verdict reads `PASSED (Studio Grade)` only when hygiene and tonal balance both pass. It prints `PASSED (technical) - TONAL BALANCE ISSUES` when the render is clean but the tonal gates fail.

---

## 3. Mix Topology & Processing-Budget Linting (`lint_graph` & `lint_processing_budget`)

Static analysis detects routing bugs and over-processing anti-patterns before audio is rendered:

- **`W008` (Unkeyed Sidechain)**: Multi-source input connected to a dynamics processor's main audio input instead of `.sidechain`.
- **`W009` (Filter Inversion)**: `LadderFilter(cutoff: 20hz)` named `hpf` or `sub_cut`. (Default is 4-pole lowpass, which mutes all audible content).
- **`W010` (Dangling FX Node)**: Node declared and connected as an input, but its output never routes to a bus or master.
- **`W011` (`HostCapabilityUnavailable`)**: Required neural model, external plugin, or external I/O sink is unavailable (install the model/plugin, pass `--freeze-nonportable`, or select `--missing=ignore|replace`; `--strict` rejects degradation).
- **`W012` (Serial Brickwall Limiters)**: Directed audio path traverses `>= 2` explicit `Limiter` or `TruePeakMaximizer` nodes in series.
- **`W013` (Stacked Enclosure Notches)**: `>= 3` peaking/notch cuts (`gain <= -2.0 dB`) in `2.5–3.3 kHz` across the graph, or `>= 2` in series along one path.
- **`W014` (Excessive Bus Stereo Width)**: `StereoImager` with `width > 1.65` on a multi-source `Bus`/`Mixer` or terminal master path.
- **`W015` (Double Mastering Into MasterBus)**: Custom upstream `Compressor`/`MultibandComp` + `Limiter`/`TruePeakMaximizer`/`SoftClipper` stack feeding an active `MasterBus` (fix with `master = MasterBus(preset: #transparent)` or `mastering: #raw`).
- **`E001` (`AudioFeedbackLoop`)**: Direct cyclic audio dependency without an intermediate delay buffer.

Run linting and mastering analysis via CLI:

```bash
cargo run --release -p tonalang --bin tona-render -- song.tona -o /tmp/song.wav --analyze
```

---

## 4. Automated Rust Test Assertions

Write hermetic audio assertions in Rust integration tests:

```rust
use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};

#[test]
fn test_song_meets_studio_standards() {
    let source = include_str!("../../../examples/obsidian_reactor.tona");
    let compiled = compile(source);
    assert!(compiled.diagnostics.is_empty(), "Diagnostics: {:?}", compiled.diagnostics);

    let graph = compiled.graph.expect("compiled graph");
    let bpm = graph.bpm;
    let mut runtime = AudioRuntime::new(44_100.0);
    runtime.load_graph(graph, false);

    // Render 10 seconds of stereo audio
    let (left, right) = runtime.render_offline(10.0);

    let analyzer = AudioAnalyzer::new(44_100.0);
    let report = analyzer.analyze(&left, &right, bpm);

    assert!(report.all_checks_passed, "Diagnostics: {:?}", report.diagnostics);
    assert!(report.true_peak_db_l <= -0.5, "True peak Left too high: {}", report.true_peak_db_l);
    assert!(report.phase_correlation > 0.0, "Phase cancellation: {}", report.phase_correlation);
    assert_eq!(report.discontinuities_count, 0, "Discontinuities detected");
}
```
