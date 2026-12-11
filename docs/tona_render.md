# `tona-render` CLI Reference

`tona-render` compiles Tona (`tonalang`, `.tona`) files or built-in presets, renders audio and GPU compute shader video offline, exports isolated stems and symbolic melody transcriptions, and produces mastering and arrangement analysis reports.

```bash
cargo run --release -p tonalang --bin tona-render -- [OPTIONS] <INPUT.tona>
cargo run --release -p tonalang --bin tona-render -- --preset <ID> [OPTIONS]
cargo run --release -p tonalang --bin tona-render -- --list-presets
```

---

## Complete Options Summary

| Flag                            | Default              | Description                                                                                                           |
| :------------------------------ | :------------------- | :-------------------------------------------------------------------------------------------------------------------- |
| `-o, --output <PATH>`           | `<input_stem>.wav`   | Output audio file path (`.wav`, `.flac`, `.ogg`, or `.mp3` with opt-in `--features mp3`)                              |
| `-d, --duration <SECS>`         | Full song length     | Override render duration in seconds (`> 0.0`)                                                                         |
| `-s, --sample-rate <HZ>`        | `48000`              | Audio sample rate in Hz (`8000`–`192000`)                                                                             |
| `-b, --bit-depth <16\|24\|32f>` | `24`                 | Output bit depth for `.wav` (`16`, `24`, `32f`) and `.flac` (`16`, `24`)                                              |
| `-a, --analyze`                 | Off                  | Print ITU-R BS.1770-4 loudness, true-peak, phase, spectral, 4-device translation, and hygiene report                  |
| `--analyze-json <PATH>`         | None                 | Write pretty-printed `AudioAnalysisReport` JSON to `<PATH>` (automatically enables `--analyze`)                       |
| `--target <TARGET>`             | Script `mastering:`  | Delivery target / gate profile for `--analyze` and `--compare-reference` (canonical name or genre alias, see §3)      |
| `--compare-reference <AUDIO>`   | None                 | Compare the rendered master bar-by-bar against a reference audio file (`.wav`/`.flac`/`.ogg`/`.mp3`)                  |
| `--reference-offset <SECS>`     | `0.0`                | Exact start offset (seconds) into `--compare-reference` (requires `--compare-reference`)                              |
| `--auto-align`                  | Off                  | Auto-align `--compare-reference` onset (requires `--compare-reference`; mutually exclusive with `--reference-offset`) |
| `--compare-json <PATH>`         | None                 | Write `ReferenceComparisonReport` JSON to `<PATH>` (directly consumable by `listen_critic.py sxs`)                    |
| `-p, --preset <ID>`             | None                 | Render one of the 14 built-in preset compositions instead of `<INPUT.tona>`                                           |
| `-l, --list-presets`            | Off                  | List all built-in preset IDs and exit                                                                                 |
| `--target-lufs <LUFS>`          | Off                  | Two-pass static integrated loudness normalization (negative target, true-peak limited)                                |
| `--solo <TRACK[,TRACK...]>`     | All tracks           | Solo one or more comma-separated generator track IDs (repeatable)                                                     |
| `--stems <DIR>`                 | None                 | Export one stereo `.wav` stem per mixer channel in a single graph pass (tracks, group/return buses)                   |
| `--export-instruments <DIR>`    | None                 | Export per-generator `.wav` files, 4 category stems, melody scores, and JSON report                                   |
| `--export-stems <DIR>`          | None                 | Alias for `--export-instruments <DIR>`                                                                                |
| `--export-melody <PATH>`        | None                 | Export isolated melodic audio (`.wav`/`.flac`/`.ogg`, or `.mp3` with `mp3` feature) + scores                          |
| `--listen <DIR>`                | None                 | Export per-section clips (`.flac` default; `.mp3` with `mp3` feature), mix checks, and charts                         |
| `--start-beat <BEAT>`           | `0.0`                | Chapter window start beat (`>= 0.0`, streamed in constant O(1) audio RAM)                                             |
| `--end-beat <BEAT>`             | Song end             | Chapter window end beat (`> 0.0`)                                                                                     |
| `--warm-tail-beats <BEATS>`     | `4.0` (if start > 0) | Silent pre-roll beats rendered before `--start-beat` to warm reverb, delay, and envelope state                        |
| `--video <PATH>`                | None                 | Export lock-step GPU compute video (`.mp4`, `.gif`, `.y4m`, or `.png`) in constant O(1) audio RAM                     |
| `--video-resolution <WxH>`      | `1280x720`           | Video resolution in pixels (`16x16`–`7680x4320`, rounded to even dimensions)                                          |
| `--video-fps <FPS>`             | `60`                 | Video frame rate (`1`–`240` FPS)                                                                                      |
| `--video-preset <NAME>`         | Script default       | Override active scene preset (`0..=18`, listed below)                                                                 |
| `--enable-external-io`          | Off                  | Enable `EXTERNAL_SIGNAL_OUT` sinks (`OscOut`, `DmxOut`, `ShmOut`) during offline rendering                            |
| `-h, --help`                    | —                    | Print usage information and exit `0`                                                                                  |
| `-V, -v, --version`             | —                    | Print package version and exit `0`                                                                                    |

---

## 1. Audio Output Formats (`.wav`, `.flac`, `.mp3`, `.ogg`)

`-o, --output <PATH>` selects the container and codec from the file extension:

| Extension | Format & Encoding                                                                                  |
| :-------- | :------------------------------------------------------------------------------------------------- |
| `.wav`    | 24-bit stereo linear PCM (`RIFF`/`WAVE`) with TPDF dither by default (`-b 16`, `-b 32f` supported) |
| `.flac`   | Lossless 24-bit stereo FLAC (`fLaC`) with TPDF dither by default (`-b 16` supported)               |
| `.mp3`    | 320 kbps CBR stereo MP3 (requires opt-in `mp3` feature; see `THIRD_PARTY_NOTICES.md`)              |
| `.ogg`    | Lossless 16-bit stereo Ogg-FLAC (Ogg-encapsulated FLAC v1.0, `<= 96 kHz`) with TPDF dither         |

```bash
tona-render examples/deep_house_sunset.tona -o /tmp/sunset.wav
tona-render examples/deep_house_sunset.tona -o /tmp/sunset_32f.wav -b 32f
tona-render examples/deep_house_sunset.tona -o /tmp/sunset.flac -s 48000 -b 24
tona-render examples/deep_house_sunset.tona -o /tmp/sunset.ogg
tona-render examples/deep_house_sunset.tona -o /tmp/sunset.mp3
```

---

## 2. Two-Pass Loudness Normalization (`--target-lufs`)

`--target-lufs <LUFS>` (for example `-14` or `-11.5`) runs a two-stage static loudness pass:

1. Streams the rendered `f32` stereo master to a temporary disk spool while measuring gated ITU-R BS.1770-4 integrated loudness.
2. Replays the spool through `LoudnessFinalizer`, applying one static programme gain to hit `<LUFS>` integrated while preserving contrast between sections and enforcing true-peak limiting (`<= -1.0 dBTP`).

```bash
tona-render examples/deep_house_sunset.tona -o /tmp/sunset_norm.flac --target-lufs -14 --analyze
```

---

## 3. Mastering, Reference Comparison, & Arrangement Diagnostics (`--analyze`, `--compare-reference`, & `--listen`)

- **`-a, --analyze`**: Prints an integrated mastering and signal-hygiene report after rendering the master (ITU-R BS.1770-4 integrated/short-term/momentary LUFS, 4x oversampled true peak in dBTP, crest factor, stereo phase correlation and width, octave-band spectral balance, 4-device playback translation summary across Studio, Laptop, Phone, and Earbuds, DC offset, non-finite sample checks, and click/discontinuity checks).
- **`--analyze-json <PATH>`**: Enables full retained-master analysis (identical to `--analyze`) and writes the complete pretty-printed `AudioAnalysisReport` JSON (including `delivery_target`, `device_translation`, `processing_budget_warnings`, and `limiter_load_db`) to `<PATH>`, creating parent directories automatically.
- **`--target <TARGET>`**: Selects the delivery target whose tonal thresholds the Studio Grade verdict is judged against (printed as `(target: CLUB)` in the verdict line). Defaults to the script's `mastering:` directive, or `auto` (streaming-flat) when none is declared. Accepts the 9 canonical targets (`auto club streaming mobile ambient deep_house dub_techno lofi boom_bap`) and the genre aliases shared with Tona's `mastering:` directive and `scripts/analyze_audio.py --target` (for example `techno`, `dnb`, `synthwave`, `house`, `dub`, `vaporwave`, `chiptune`, `hip_hop`, `cinematic`, `pop`; the full table is `DeliveryTarget::GENRE_SYNONYMS`). Unknown labels fail loudly. The override affects analysis only, never the rendered audio.
- **`--compare-reference <AUDIO>`**: Compares the rendered master bar-by-bar against a reference audio file (`.wav`, `.flac`, `.ogg`, `.mp3`, or `.aiff`), printing loudness, stereo dynamics, ISO octave tonal deltas, multi-stem chroma/envelope fidelity, lowest-scoring bars, and suggested side-by-side (`SxS`) listening windows. Supports constant meters and variable-BPM `MasterTempoMap` curves.
  - **`--reference-offset <SECS>`**: Exact start offset (seconds) into the reference file (default `0.0`).
  - **`--auto-align`**: Automatically aligns the reference's opening musical onset against the rendered master (mutually exclusive with `--reference-offset`).
  - **`--compare-json <PATH>`**: Writes the pretty-printed `ReferenceComparisonReport` JSON to `<PATH>`, directly consumable by `scripts/listen_critic.py sxs --compare-json`.
- **`--listen <DIR>`**: Writes an arrangement and mix-translation session into `<DIR>`, including per-section audio clips (lossless `.flac` on default LGPL-free builds; 320 kbps CBR `.mp3` when built with `--features mp3`), one mute-one audibility render per part, harmonic clash and repetition checks, `arrangement.png`, `spectrum.png`, and JSON/Markdown reports. When invoked without `-o`, `--analyze`, `--analyze-json`, `--compare-reference`, or `--video`, `tona-render` writes only `<DIR>` and leaves the current directory untouched.

```bash
tona-render examples/deep_house_sunset.tona -o /tmp/sunset.wav --analyze --analyze-json /tmp/sunset_analysis.json
tona-render examples/deep_house_sunset.tona -o /tmp/sunset.wav --compare-reference /tmp/reference.wav --auto-align --compare-json /tmp/sunset_compare.json
tona-render examples/deep_house_sunset.tona --listen /tmp/sunset_listen
```

---

## 4. Soloing, Stems, Instrument Isolation, & Melody Export

- **`--solo <TRACK[,TRACK...]>`**: Renders only the named comma-separated generator track IDs while keeping their downstream bus and return FX routing active.
- **`--stems <DIR>`**: Exports one stereo `.wav` per mixer channel (`<channel_id>.wav`) in a **single full-graph evaluation pass** and constant O(1) chunk RAM, preserving live cross-track sidechain compression, equal-power panning, sub-buses, return sends, and `MasterTempoMap` curves.
- **`--export-instruments <DIR>`** (alias `--export-stems <DIR>`): Writes `<track_id>.wav` for every active generator, four grouped stems (`stem_drums.wav`, `stem_bass.wav`, `stem_melody.wav`, `stem_pads.wav`), `melody_score.txt` and `melody_score.json`, and `instruments_report.json` (per-track LUFS, sample peak, true peak, crest factor, note count).
- **`--export-melody <PATH>`**: Renders isolated melodic tracks to `<PATH>` alongside bar-by-bar 16th-step symbolic melody transcriptions (`<PATH>.txt` and `<PATH>.json`). Combine with `--solo` to select specific melodic tracks.

```bash
tona-render examples/deep_house_sunset.tona --solo sub,mid_bass,chord_bed -o /tmp/rhythm_section.wav
tona-render examples/deep_house_sunset.tona --stems /tmp/mixer_stems
tona-render examples/deep_house_sunset.tona --export-instruments /tmp/instrument_pack
tona-render examples/deep_house_sunset.tona --export-melody /tmp/melody.wav
```

---

## 5. Beat-Window Chapter Rendering (`--start-beat`, `--end-beat`, `--warm-tail-beats`)

Render a beat range of a song without modifying the `.tona` file. Chapter windows stream in constant O(1) audio RAM with bounded warm pre-roll across both constant and variable-BPM `MasterTempoMap` curves:

```bash
tona-render examples/deep_house_sunset.tona \
  --start-beat 32 --end-beat 64 --warm-tail-beats 4 \
  -o /tmp/chapter_window.wav
```

---

## 6. Built-In Presets (`-l, --list-presets`, `-p, --preset`)

List or render any of the 13 bundled Tona preset compositions without an external `.tona` file:

```bash
tona-render --list-presets
tona-render --preset apex_techno -o /tmp/apex_techno.wav -d 8.0 --analyze
```

---

## 7. Audio-Reactive GPU Video Export (`--video`)

`--video <PATH>` renders lock-step GPU compute shader frames driven by `VideoOut` audio features into `.mp4`, `.gif`, `.y4m` (`YUV420p`), or a `.png` image sequence, streaming stereo audio chunks in constant O(1) audio RAM without buffering the full song in memory.

Available `--video-preset <NAME>` values (`0..=18`):
`cyberpunk_spectrum`, `studio_meters`, `lissajous_oscilloscope`, `neon_tunnel`, `fractal_mandala`, `plasma_aurora`, `radial_harmonics`, `chladni_cymatics`, `synthwave_canyon`, `voronoi_caustics`, `quantum_attractor`, `blackhole_gravitational`, `cyber_city_rain`, `crystal_cavern`, `solar_eclipse`, `lotus_zen_garden`, `celestial_magnetosphere`, `minimal_spline`, `custom_shader`.

```bash
tona-render examples/visuals/18_user_codable_tona_shader.tona \
  -o /tmp/shader18.wav \
  --video /tmp/shader18.mp4 \
  --video-resolution 1280x720 \
  --video-fps 60
```
