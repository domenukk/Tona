# M39 — Full Sample-Based Timeline & End-to-End DAW Release Closure

> **Normative References:** [`crates/tonalang/SPEC.md`](../../crates/tonalang/SPEC.md) (§13–§16) · [`docs/design/studio_concept.md`](./studio_concept.md) · [`docs/design/core_sync_persistence.md`](./core_sync_persistence.md) · [`AGENTS.md`](../../AGENTS.md) · [`LOOP.md`](../../LOOP.md)

This design document defines milestone **`M39`** (`M39.1`–`M39.11`) to close every sample-based timeline, audio DSP, mixer/metering, automation, sequencer, Live session, export, video, collaboration, editor, and AI gap audited across the full Tona / Tona Web + Native stack.

---

## Architecture Principles

1. **Audio Clips Are First-Class `SPEC.md` §13.2 / §14.2 Citizens**:
   - Every audio clip placed, dropped, recorded, or bounced on the timeline maps directly to an `Audio(...)` track declaration plus canonical `song { <track> <pos> "<path>" [from:] [dur:] [loop:] [gain:] [fade_in:] [fade_out:] [warp:] [bpm:] [pitch:] [reverse] [mute] [name:] }` rows.
   - Real decoded PCM lives in `Arc<[f32]>` shared buffers (zero RT-thread `Vec<f32>` clones), persisted per content hash (`sha256`) in binary OPFS / IndexedDB CAS and synchronized across `#s=<hash>` peers via `POST /api/samples/upload` + `GET /api/vibe/blobs/<sha256>`.
2. **One Source of Truth for Telemetry, Automation, Undo & Live Clips**:
   - Web `AudioWorklet` streams zero-allocation binary telemetry containing master + per-track L/R peaks, ITU-R BS.1770-4 K-weighted LUFS, real stereo phase correlation, active modulation arcs, compressor gain reduction, and `active_source_spans`.
   - `StudioCore` owns a single undo/redo transaction per committed user gesture (no double undo/redo, no per-pixel drag flooding, no pre-undo clip clobbering).
   - Zero fake `setLiveNodeParameter(..., '<ui_event>', 1.0)` markers, zero phantom UI-only clips, and zero misleading native-only VST3/CLAP dialogs on Web.

---

## Track Breakdown (`M39.1` – `M39.11`)

### Wave 1 — Core Audio Clip DSP & P0 Studio Integrity

- **`M39.1` — Audio Clip DSP (`WarpNode`, Pitch, Reverse, Duration, Fades/Crossfades), Mid-Clip Seeking, Post-FX Bounce/Stems, & `WAVE_FORMAT_EXTENSIBLE`**:
  - Wire `WarpNode` / time-stretching (`#beats`, `#complex`, `#complex_pro`, `#off`, `bpm:`) on `Audio()` clips with automatic BPM/natural-duration resolution (eliminating hardcoded `4bars` truncation).
  - Fix clip `pitch:` numeric parsing, one-shot `reverse` honoring `from:`, `5 ms` de-click release on `Audio()` tracks, `fade_in`+`gain:` restoration at clip end, overlapping fade clamping, adjacent equal-power crossfades, and `Arc<[f32]>` zero-clone `reload_sampler_clip_if_changed`.
  - Fix mid-clip seeking across live Web (`seek_live_in_place`), paused/native warm seek (`seek_to_beat_warm` advancing offset by `target - clip_start`), and offline sub-range render (`prepare_offline_runtime_window`).
  - Tap post-FX track chain tail for `bounce_in_place` and stem export, emit explicit `dur:`, and fail loudly without dangling rows; delegate `WAVE_FORMAT_EXTENSIBLE` / 8-bit / 32-bit-int WAVs cleanly to Symphonia.
- **`M39.2` — Single-Step Undo/Redo, Drag Coalescing, Drum `+ Add Voice`, `+ EnvFollow`/LFO, Automation Unification & Live Recording, & Piano Roll Expression/MIDI `note_off`**:
  - Eliminate double Web undo/redo and `preservedClips` overwrite; coalesce pan/sends/master/tempo/automation/Bode/mod-depth/fade drags onto `onEnd`.
  - Auto-declare `<voice> = Drum(#<voice>)` + `mix {}` on Drum Matrix `+ Add Voice`; fix `+ EnvFollow` (`EnvelopeFollower` + sidechain source routing) and add LFO rate/shape/sync/bipolar/Hz-scaled depth UI.
  - Unify Automation Lanes across Flutter, `tona_studio_core`, and `tona_studio_wasm` onto canonical parameter paths (fixing 3-way lane index mismatch, curve bar-1 reset, unit/curve loss, wrong-lane delete, Master Tempo `#smooth`/`#lin` ramps & delete, inline clip envelopes, arbitrary synth/FX targets, and Read/Touch/Latch/Write live automation recording).
  - Unify Piano Roll expression lanes (eliminating triple-dispatch, linear-vs-log mismatch, and rest-shifted `NoteId`s), wire `WasmAudioRuntime::note_off` + MIDI duration recording + CC64 sustain + CC1 mod wheel + real PitchBend + slide/glide UI, and persist Sampler Chop custom slice markers into `.tona`.

### Wave 2 — Sample Timeline UI, Waveforms, Web Recording, Comping & Binary CAS Sync

- **`M39.3` — OS/Browser Drag-and-Drop Audio Placement, Multi-Stem Import, Real `MipmapWaveformPyramid` Timeline Waveforms, Inspector Audio Controls & `Audio()` Preloader**:
  - Add HTML5 OS `dragover`/`drop` directly onto `(track, beat)` + multi-file stem importer (`input.multiple = true`), make internal `BrowserItem` drops honor `(track, beat)`, create real `Audio()` tracks from `+ Add Track -> Audio`, wire `MipmapWaveformPyramid` signed zoom-LOD waveforms into `InteractiveArrangementClipCard` (reflecting `gain`, `fade_in`/`fade_out` curve, `from:`, `warp`, `reverse`, and `.wav` filename), fix Inspector `pitch:`/`reverse`/`warp:`/`bpm:`/`loop:`, and extend `preloadScriptSamples` to match `Audio("...")` and `song { track pos "..." }`.
- **`M39.4` — Web Take Recording Into `song {}`, Monitoring, Latency Comp, Count-In / Auto-Punch, Multi-Take Comping Lanes, Binary OPFS/CAS Storage & `#s=<hash>` Sample Sync**:
  - Auto-number recorded takes (`audio/rec/<track>_take<N>.wav`), insert `song {}` track rows on stop, remove start/stop double-dispatch, disable browser AGC/NR/EC and honor selected `deviceId`, remove 60 s silent cap via chunked pre-allocated buffers, add live input monitoring + round-trip latency compensation + count-in + loop-brace auto-punch, wire multi-take comping lanes (`comp_takes_with_equal_power_crossfade`), replace RAM-only `OpfsStore` & monolithic hex IDB manifest with per-asset binary OPFS/IDB CAS, and sync audio assets across `#s=<hash>` peers via `/api/samples/upload` + `/api/vibe/blobs/<sha256>`.

### Wave 3 — Meters, LUFS, Mixer Routing, Device Rack, & Timeline/Track Ergonomics

- **`M39.5` — Per-Track/Return VU Meters, True BS.1770-4 LUFS, Live Mod Rings, Real Mixer Routing & Device Rack Polish**:
  - Stream per-track L/R peaks, BS.1770-4 K-weighted LUFS (momentary/short-term/integrated), real phase correlation, per-slot compressor GR, active modulation arcs, and `active_source_spans` in Web binary telemetry.
  - Wire Return A/B strips to `send_1`/`send_2` (hiding internal returns from instrument strips and preserving solo-safe tails), add real `Bus()` Output routing, pre/post-fader sends, phase invert (`Ø`), per-track stereo width, and live `limiter_ceiling`; fix Device Rack slot-index targeting, slot-0 guard, drag-reorder, persistent user presets, real per-track log-scale EQ FFT + interactive EQ nodes, user `macro` editor UI, and proper `kIsWeb` gating of native VST3/CLAP dialogs.
- **`M39.6` — Empty-Lane Clip Creation, Marquee Multi-Clip Editing, 1-Click Track Instrument Swapper, Always-Visible `+ Track`, Track Reorder/Resize/Folders/Freeze, Mid-Song Meter & Zero Fake DSP Markers**:
  - Persist double-click/pencil empty-lane clip creation into `.tona`, mount `ArrangerSelectionViewModel` with rubber-band marquee + Shift-click multi-select + multi-clip drag/trim/copy/paste/delete + fixed `track_id` Consolidate, add 1-click Instrument/Type picker on track header & slot 0, keep `+ Add Track` accessible above the fold, add drag-to-reorder tracks, per-track height resize, folder buses, non-destructive Track Freeze/Unfreeze, full-fidelity `Duplicate Track`, mid-song meter changes, and remove all fake `setLiveNodeParameter(..., '<ui_event>', 1.0)` markers.

### Wave 4 — Live Session View & Sequencer Depth

- **`M39.7` — Independent Per-Track Live Session Launcher, Quantized Launch, Follow Actions, Web Section Morphing & Master Punch-In FX**:
  - Implement true per-track independent clip playback in `AudioRuntime` / `WasmAudioRuntime`, audible `stopClipTrack`, bar/beat-quantized clip/scene launch, distinct follow actions (`Next`/`Repeat`/`Random`/`First`) executed by `AudioRuntime`, smooth Web `morph_to_section`, Return-to-Arrangement + Session-to-Arrangement recording, and real master buffer-repeat Stutter / tape-stop pitch ramp / bitcrush / rhythmic-gate Punch-In FX with independent per-pad release and live-position Bake to Script.
- **`M39.8` — True Polyphonic Piano Roll, Multi-Pad `DrumRack` Editor, Off-Grid/Triplet/Box-Select & Unquantized MIDI Recording**:
  - Support independent per-note length/velocity on overlapping beats, off-grid micro-timing nudge & triplet grids (`1/8T`, `1/16T`), rubber-band multi-note select + group drag/resize/copy/paste/delete, brush paint, melodic ratchets, unquantized/overdub/replace MIDI recording + timed retroactive capture; add >2-bar drum patterns, multi-pad `DrumRack` with per-pad sample drop & choke groups, flams, and per-pattern swing/groove.

### Wave 5 — Projects, Real Exports, WebGPU Video, Enforced Collab, Editor IDE & Streaming AI

- **`M39.9` — Multi-Project Manager, Real Exports (FLAC, Stems ZIP, Real Audio+Video Export, Valid Ableton `.als`, Open `.tona`) & Transferable Worker Buffers**:
  - Multi-project switcher/manager (New/Open/Save As/Rename/Delete/Import `.tona`), wired `flac_codec.rs` FLAC export, single-download Stems `.zip`, sample-rate/normalization/dither options, transferable `ArrayBuffer` worker WAV returns, real WebCodecs/MediaRecorder muxed Web video+audio export (replacing unplayable raw RGB565 `.mp4`) & audio-reactive `.gif` at all sizes, valid Ableton Live `.als` schema, `oncancel` file-picker fix, and non-destructive project title interaction.
- **`M39.10` — WebGPU/WebGL2 Video Stage Shaders, Enforced Collab RBAC & Client OT, Editor IDE (`hover`, `Cmd+F`, `active_source_spans`, Problems) & Streaming Cancellable AI Co-Producer**:
  - Real WebGPU/WebGL2 shader canvas executing Tona visual shaders on Web; enforce `handle_role_checked_client_message` + `CapabilityToken` on WebSocket collab + client-side unacked edit OT rebasing; wire `get_hover_info` tooltips, Rust `active_source_spans`, `Cmd+F` Find & Replace, multi-error Problems list, column-accurate squiggles, Go-to-Definition, and debounced typing; wire `/api/agent/chat` live token/tool streaming, `/api/agent/cancel` Stop button, and `AgentTaskMode` selector.

### Wave 6 — Whole-Stack Verification, `M37.2` Artifact Refresh & Adversarial Release Sign-Off

- **`M39.11` — Full Toolchain, Hygiene, Rust/Flutter/Vitest/Playwright E2E, 53-Artifact `M37.2` Refresh, Live Server Sync & Step 3/4 Adversarial Certification**.
