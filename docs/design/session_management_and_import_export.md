# Session Packaging (`.tona`), Single-Pass Parallel Stem Bouncing, MIDI & Ableton Live 12 (`.als`) Export

**Status:** Canonical Specification (`Track Group AM` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates:** `crates/tonalang/src/render_output.rs`, `crates/tonalang/src/workspace/`, `crates/tonalang/src/collab/storage.rs`, `crates/tona-video/src/export.rs`
**Related Docs:** [`multi_file_modular_tonalang_workspace.md`](./multi_file_modular_tonalang_workspace.md), [`sample_manipulation_warping_and_timeline_audio_clips.md`](./sample_manipulation_warping_and_timeline_audio_clips.md), [`sota_ableton_collab_daw_master_design.md`](./sota_ableton_collab_daw_master_design.md)

---

## 1. Executive Summary & Universal Studio Interoperability

A professional collaborative DAW must guarantee zero-lock-in interoperability across desktop studios, cloud sessions, mixing/mastering engineers, and external DAWs:

1. **Atomic `.tona` Zstd Project Bundle (`TonaBundleArchive`)**: Packages the entire multi-file workspace (`main.tona`, `tracks/*.tona`, `project.json`, content-addressed 24-bit FLAC `samples/` & `vstems/`, `comments/threads.json` + warm 1-bar previews, and `history/session_journal.wal.jsonl`) into a single portable archive using pure-Rust `tar` + `zstd`.
2. **Single-Pass Parallel Multi-Track Stem Bouncing (`render_stems_parallel`)**: Evaluates the audio graph once while tapping every track's post-fader/post-insert bus and every auxiliary return bus (`Send A Reverb`, `Send B Delay`) in parallel—guaranteeing that sidechain keys (`drums.kick > bass.duck.sidechain`) and shared random/LFO phases are 100% consistent across all stems and satisfy the **Pre-Limiter Stem-Sum Null Test (`< -90 dBFS` residual)**.
3. **Two-Pass ITU-R BS.1770-4 Loudness Mastering & Synchronized GPU Video Export**: Integrates `LoudnessNormalizerNode`, `SpectralBalancerNode`, `TruePeakMaximizerNode` (`LookaheadGainEnvelope`, `<= -1.0 dBTP`), and `crates/tona-video` (`60 FPS` H.264/YUV420p `.mp4` + `256 kbps` AAC muxing).
4. **Native Ableton Live 12 Set (`.als`) & Standard Type-1 MIDI (`.mid`) Export/Import**: Exports gzipped Ableton Live XML (`.als`) preserving tracks, locators, MIDI clips, warped audio clips (`<WarpMarkers>`), and automation envelopes.

---

## 2. The `.tona` Bundle Format (`crates/tonalang/src/workspace/bundle.rs`)

Built on pure-Rust `tar`, `zstd`, and `sha2`/`blake3` crates:

```
[4B Magic: b"VIBE"] [2B Version: 0x0002] [2B Flags] [32B BLAKE3 Manifest Hash] [Zstd TAR Stream]
├── main.tona                         # Canonical root script & arrangement
├── tracks/                         # Modular track .tona files
│   ├── 01_drums.tona
│   ├── 02_sub_bass.tona
│   └── 03_chords.tona
├── project.json                    # UI layout preset, track colors, hardware I/O map
├── samples/                        # Lossless 24-bit FLAC deduplicated sample assets
├── vstems/                         # Content-addressed frozen remote VST stems (<sha256>.vstem)
├── comments/                       # Spatial/temporal comment threads & 1-bar FLAC previews
└── history/
    └── session_journal.wal.jsonl   # Append-only Write-Ahead Log & branching Undo DAG
```

- **Content-Addressed Sample Deduplication**: Multiple takes or sliced clips referencing the same audio recording store the underlying FLAC payload once under `samples/<sha256>.flac`, keeping `.tona` bundle sizes minimal for fast cloud/peer replication.

---

## 3. Single-Pass Parallel Multi-Track Stem Bouncing & Null-Test Invariant

Sequential stem rendering (soloing Track 1 and rendering the song, then soloing Track 2 and re-rendering) is both $N\times$ slower and acoustically broken when tracks interact via sidechain compression (`drums.kick > bass.duck.sidechain`), cross-track FM (`AudioRateModulator`), or shared busses.

Tona's `AudioRuntime::render_stems_parallel` executes **one unified graph pass**:

1. For every block of `256` frames, `AudioThreadState` processes all nodes in topological wavefront order.
2. Before summing into `MasterBusNode`, the stem recorder taps the stereo output buffer of each track's terminal node (`drums__bus`, `bass__bus`, `chords__bus`) and each auxiliary return bus (`space_reverb`, `tape_delay`) into chunked streaming WAV/FLAC writers (`Track Q.2` streaming writer so 55-minute stem exports use `< 64 MB` RAM!).
3. **Mathematical Null-Test Invariant**:
   Let $S_k[n]$ be the rendered stereo sample of Track Stem $k$ and $R_m[n]$ be Return Bus Stem $m$. Prior to master-bus nonlinear limiting (`MasterBusNode`), their sample-by-sample sum equals the pre-master mix bus bit-for-bit:
   $$\max_n \left\| \left(\sum_{k=1}^{K} S_k[n] + \sum_{m=1}^{M} R_m[n]\right) - Y_{\text{pre\_master}}[n] \right\|_\infty \le 10^{-5} \; (-100\text{ dBFS})$$

---

## 4. Ableton Live 12 Set (`.als`) & Type-1 MIDI (`.mid`) Interoperability

### 4.1 Ableton `.als` Gzipped XML Exporter (`export_als_midi.rs`)

An Ableton `.als` file is a gzip-compressed UTF-8 XML document (`<Ableton MajorVersion="5" MinorVersion="12.0">`). `AbletonLiveSetExporter::export_to_als` maps the `TonaWorkspace` directly into Ableton's schema:

1. **Tempo, Time Signature & Locators**: Maps `main.tona` `bpm`, `meter`, and `arrange [...]` section boundaries to `<Tempo>`, `<TimeSignatures>`, and `<Locators><Locator Time="..." Name="Drop" /></Locators>`.
2. **MIDI Tracks (`<MidiTrack>`)**: Maps each melodic/drum `tracks/*.tona` module to a `<MidiTrack>` with matching `<Color>`, `<TrackDelay>`, mixer `<Volume>` / `<Pan>`, and `<MidiClip>` containers populated with `<KeyTracks><KeyTrack><Notes><MidiNoteEvent Time="..." Duration="..." Velocity="..." OffVelocity="..." /></Notes></KeyTrack></KeyTracks>`.
3. **Audio & Frozen VST Tracks (`<AudioTrack>`)**: Maps timeline `AudioClip`s and frozen `.vstem` tracks to `<AudioClip>` elements with `<SampleRef>`, `<WarpMode>` (`0 = Beats`, `1 = Tones`, `2 = Texture`, `3 = Re-Pitch`, `4 = Complex`, `6 = Complex Pro`), and `<WarpMarkers><WarpMarker SecTime="..." BeatTime="..." /></WarpMarkers>` computed directly from the clip's `WarpMap`!
4. **Automation Envelopes (`<AutomationEnvelopes>`)**: Maps `.envelope([...])` breakpoints and curve tensions to `<EnvelopeTarget>` and `<FloatEvent Time="..." Value="..." CurveControl1X="..." />`.

### 4.2 Bidirectional Type-1 Standard MIDI File (`.mid`) Import & Export

- **Export**: Writes multi-track Type-1 `.mid` (`480 PPQN`) including the full multi-BPM tempo map (`FF 51 03`), time signature meta-events (`FF 58 04`), per-note velocities, and MPE per-channel pitch-bend (`Track F.3`).
- **Import**: Dragging any `.mid` file onto the Arrangement Timeline splits each MIDI track into a clean `tracks/<num>_<name>.tona` module wired to an appropriate `stdlib` instrument (`rhodes_mk1`, `felted_piano`, `reese_sub`, `kit_909`) and adds the `import` statement to `main.tona`.

---

## 5. Verification & Quality Gates

1. `test_tona_bundle_zstd_tar_roundtrip_and_sample_deduplication`: Package a multi-track workspace with 2 clips sharing `amen.wav`, comment pins, and WAL history into `project.vibe`; extract into a fresh directory and assert byte-identical `.tona` files, `1` deduplicated FLAC sample blob, and bit-identical rendered audio.
2. `test_parallel_stem_bouncer_pre_master_null_test_under_sidechain_ducking`: Render a 4-track project where `01_drums.kick` sidechain-ducks `02_bass` and `03_chords` feeds `space_reverb`; sum all exported track stems + `space_reverb` stem and assert max sample difference against the pre-master bus is `< 1e-5` (`<= -100 dBFS`).
3. `test_ableton_als_export_gzip_xml_schema_warp_markers_and_midi_notes`: Export a workspace containing both MIDI sequences and a warped `AudioClip` to `out.als`; gunzip and parse XML, asserting valid `<Ableton>` root, `<MidiTrack>` notes, `<AudioClip>` `<WarpMarkers>`, and `<Locator>` section markers.
