# Sample Manipulation, Multi-Take Comping, Elastic Warping, RGB Mipmap Waveforms & Sample-Accurate Transport

**Status:** Canonical Specification (`Track Group Y` & `Track Group AH` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates & Packages:** `crates/tonband/src/modules/warp/`, `crates/tonband/src/modules/sampler/`, `crates/tonband/src/dsp/sinc_interp.rs`, `crates/tonalang/src/runtime/live_control.rs`, `tona/lib/src/features/arranger/sample_timeline_clip_view.dart`, `tona/lib/src/features/sequencer/sampler_chop_panel.dart`
**Related Docs:** [`dsp_modules_plugin_hosting_and_audio_engine.md`](./dsp_modules_plugin_hosting_and_audio_engine.md), [`distributed_audio_sync_and_warm_preroll.md`](./distributed_audio_sync_and_warm_preroll.md), [`multi_file_modular_tonalang_workspace.md`](./multi_file_modular_tonalang_workspace.md)

---

## 1. Executive Architecture Overview

Sample-based workflows—recording live vocals/instruments, comping loop takes, cutting and shuffling audio clips on the arrangement timeline, aligning transients to swung/triplet grids, warping loops across tempo changes, and slicing breaks into 16/128-pad drum racks—form the backbone of modern production in **Ableton Live 12**, **Bitwig Studio 5**, and **FL Studio 24**.

Tona unifies sample-based production across `crates/tonband`, `crates/tonalang`, and `tona` around four non-negotiable guarantees:

1. **First-Class Tona AST & Bi-Directional Lens Integration**:
   - Every timeline audio clip, sample slice, fade handle, clip gain adjustment, and warp marker is represented cleanly in the track's `.tona` module (`tracks/<track>.tona`) and mapped via `AudioClipLens` (`FileSpanRef`) so GUI timeline edits and Tona code stay 100% synchronized.
2. **Real-Time 4-Level Multi-Channel RGB Spectral Mipmap Waveforms**:
   - Both live recorded takes and loaded WAV/FLAC files build a 4-level decimated peak/RMS + 3-band spectral RGB pyramid (`1:1`, `1:16`, `1:256`, `1:4096`) per channel (`Left`, `Right`), rendering 60–120 FPS stereo split or summed mono waveforms at any zoom level from 64-bar overview down to individual sample points.
3. **6-Algorithm Elastic Warping (`WarpNode`) + Bandlimited 8-Tap Sinc Playback (`MipMappedSampleBuffer`)**:
   - Combines `MipMappedSampleBuffer` (256-phase $\times$ 8-tap Kaiser-windowed sinc LUT with octave mipmaps, `< -65 dBFS` alias rejection) and `WarpNode` (`Beats`, `Tones`, `Texture`, `RePitch`, `Complex`, and cepstral formant-preserving `ComplexPro`) with piecewise linear `WarpMarker` mapping.
4. **Exact Mid-Clip Bar/Beat Start, Stop & Seek with 2048-Sample STFT Pre-Warm**:
   - Starting or seeking playback at any bar/beat $B$ evaluates the inverse piecewise warp map $n_{\text{source}}(B)$ for every clip spanning across $B$, primes the 2048-sample phase-vocoder analysis window during `seek_to_beat_warm`, and applies a 64-sample $\cos^2/\sin^2$ de-click envelope so playback starts, stops, and loops at arbitrary bar/time coordinates with zero clicks or phase drift.

```
+--------------------------------------------------------------------------------------------------------------------+
|                                        TONA END-TO-END SAMPLE PIPELINE                                           |
+-----------------------------------+----------------------------------------+---------------------------------------+
| 1. INGESTION, RECORDING & COMPING | 2. TIMELINE CLIP SURGERY & GRID        | 3. ELASTIC WARPING & CHOPPING         |
| - Multi-channel lock-free `rtrb`  | - 4-Level L/R RGB Spectral Mipmaps     | - 6 Warp Modes (`Beats`, `Tones`,     |
|   capture (Inputs 1..32, Resample)| - Razor Split (`C`/`⌘E`) + 2ms xfade   |   `Texture`, `RePitch`, `Complex`,    |
| - Real-time mipmap waveform build | - Slip Content (`⌥+Drag`) & Shuffle    |   `ComplexPro` Formant Retention)     |
| - Loop-Record Take Lanes with     | - Corner Fade Curves & Gain Handle     | - Spectral Flux Onset Detector        |
|   Swipe-to-Comp & 4ms crossfades  | - Adaptive + Triplet (`⌘3`) + Groove   | - Piecewise `WarpMarker` Time Map     |
|                                   |   Grid with 8px Magnetic Snapping      | - 1-Click Slice to 16/128-Pad Rack    |
+-----------------------------------+----------------------------------------+---------------------------------------+
                                                        |
                                        +---------------+---------------+
                                        |                               |
                         [ MID-CLIP BAR/BEAT SEEK ENGINE ]       [ TONALANG AST LENS SYNC ]
                         - Inverse `WarpMap` frame solver        - Clean `AudioClip` & `.clip(...)` DSL
                         - 2048-frame STFT pre-warm              - Zero-loss byte-span AST surgery
                         - 64-sample cos²/sin² de-clicker        - Synced with `SamplerChopPanel`
```

---

## 2. Live Multi-Channel Audio Recording & Loop-Take Comping

### 2.1 Lock-Free Input Capture & Real-Time Waveform Pyramid Construction

```mermaid
sequenceDiagram
    participant HW as Audio Driver / WebAudio Input (1..32 / Resample)
    participant RT as Real-Time Audio Thread (`AudioThreadState`)
    participant RB as Lock-Free `rtrb<f32>` (65,536 Frames)
    participant WK as Non-RT `RecordingWorker`
    participant UI as Flutter `SampleTimelineClipView`

    HW->>RT: Incoming 128/256-sample PCM block
    RT->>RT: Check `punch_in_sample <= current_sample < punch_out_sample`
    RT->>RB: Push non-blocking stereo/mono slice (0 heap allocs)
    RB->>WK: Drain frames -> Stream to `samples/rec_<track>_take_<N>.wav`
    WK->>WK: Update 4-level `MipmapWaveformPyramid` (Min/Max, RMS, Low/Mid/High RGB)
    WK->>UI: Emit incremental `WaveformTileUpdate` (60 FPS live growing waveform)
```

1. **Input Sources**:
   - External Hardware Inputs (`Mono 1..32`, `Stereo Pairs 1/2 .. 31/32`).
   - Internal Bus Resampling (`Resample Master`, or any track's post-fader output).
2. **Sample-Accurate Punch-In / Punch-Out**:
   - Armed tracks support pre-roll count-in (`1 Bar`, `2 Bars`, `4 Bars`) and locator-bounded Punch-In (`punch_in_sample`) / Punch-Out (`punch_out_sample`) with a `2 ms` cosine fade-in/out at punch boundaries.
3. **Multi-Take Loop Comping Lanes**:
   - Recording across a looped timeline region (`[B_{\text{loop\_start}} .. B_{\text{loop\_end}}]`) automatically stacks each pass into a collapsible **Take Lane (`Take 1`, `Take 2`, `Take 3`, ...)** beneath the track's main lane.
   - **Swipe-to-Comp Gesture**: Dragging across a region of `Take 2` promotes that segment to the active comp lane, automatically inserting `4.0 ms` equal-power crossfades ($w_A^2 + w_B^2 = 1.0$) at take boundaries and updating the track's `.tona` `clip(...)` sequence.

---

## 3. Multi-Channel RGB Spectral Mipmap Waveforms (`MipmapWaveformPyramid`)

To render hours of multi-track stereo audio at 60–120 FPS without GPU/CPU stalls or aliasing when zooming from a 64-bar bird's-eye view down to single-sample zero-crossings, `crates/tonband/src/dsp/waveform_pyramid.rs` precomputes a 4-tier pyramid per channel:

```rust
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct WaveformPyramidBucket {
    /// Minimum sample peak in bucket [-1.0, 1.0].
    pub min_peak: f32,
    /// Maximum sample peak in bucket [-1.0, 1.0].
    pub max_peak: f32,
    /// Root-mean-square energy in bucket [0.0, 1.0].
    pub rms: f32,
    /// Normalized 3-band spectral energy (0..=255) for Rekordbox/Serato/Ableton RGB coloring:
    /// Low (< 250 Hz), Mid (250 Hz .. 2.5 kHz), High (> 2.5 kHz), plus transient flag bit.
    pub spectral_rgb_flags: [u8; 4],
}
```

| Mipmap Level |     Samples per Bucket     | Typical Zoom Domain (`pixelsPerBeat` @ 120 BPM)        |     Memory per Minute of Stereo 48 kHz Audio      |
| :----------: | :------------------------: | :----------------------------------------------------- | :-----------------------------------------------: |
| **Level 0**  |      `1:1` (Raw PCM)       | Micro-sample / zero-crossing zoom (`> 1024 px/beat`)   | Shared with `MipMappedSampleBuffer` (`0 B` extra) |
| **Level 1**  |  `16` samples (`0.33 ms`)  | Transient & warp-marker editing (`128 – 1024 px/beat`) |                  `2.88 MB / min`                  |
| **Level 2**  | `256` samples (`5.33 ms`)  | Standard phrase & bar arrangement (`16 – 128 px/beat`) |                  `180 KB / min`                   |
| **Level 3**  | `4096` samples (`85.3 ms`) | Full-song & 55-min epos overview (`< 16 px/beat`)      |                 `11.25 KB / min`                  |

### 3.1 Channel & Spectral Display Modes in Flutter (`sample_timeline_clip_view.dart`)

- **Stereo Split (L/R) vs. Summed Mono**:
  - Stereo clips render Left (`ch 0`) in the upper half-lane and Right (`ch 1`) in the lower half-lane separated by a `-inf` zero-line axis, immediately revealing stereo panning imbalances or Haas offsets on the timeline.
- **Dual-Envelope Silhouette + Spectral Coloring**:
  - Outer silhouette traces `[min_peak .. max_peak]` (True Peak envelope); inner high-opacity core traces `[-rms .. +rms]` (perceived loudness body).
  - Color mode switches between **Track Semantic Color** and **3-Band Spectral RGB** (`Low < 250 Hz` Deep Sapphire `#38BDF8`, `Mid 250 Hz – 2.5 kHz` Emerald `#10B981`, `High > 2.5 kHz` Amber/Coral `#F59E0B` / `#F43F5E`) so kicks, snares, and hi-hats are visually unmistakable inside a drum loop before even pressing Play!

---

## 4. Timeline Audio Clip Surgery, Adaptive Grids & Magnetic Snapping

### 4.1 Non-Destructive Clip Operations

Every timeline clip is a view over a shared `Arc<MipMappedSampleBuffer>` governed by `AudioClipLens`:

1. **Razor Split (`C` tool or `⌘E` at playhead)**:
   - Splits `clip` at beat $B_{\text{cut}}$ into two contiguous clips where Clip 1 has `dur = B_cut - B_start` and Clip 2 has `at = B_cut`, `offset = offset_1 + WarpMap^{-1}(B_cut - B_start)`, and applies a default `2.0 ms` anti-click crossfade at $B_{\text{cut}}$.
2. **Slip Editing (`⌥ + Horizontal Drag` inside clip body)**:
   - Shifts `offset` forward or backward within the audio file while keeping `at` (timeline start beat) and `dur` (timeline length) locked in place.
3. **Shuffle Move (`⌘ + Drag`)**:
   - Dragging a clip over an adjacent clip swaps their timeline positions contiguously with zero gap or overlap.
4. **Clip Gain, Pitch & Corner Bézier Fades**:
   - Top-edge horizontal drag handle adjusts non-destructive clip `gain` (`-inf .. +12.0 dB`, dynamically scaling the rendered waveform height in real time!).
   - Top-left and top-right fade handles adjust `fade_in` and `fade_out` durations with draggable curvature tension (`#linear`, `#exp`, `#log`, `#s_curve`).
   - Overlapping two clips on the same lane automatically creates an equal-power crossfade region.
5. **Zero-Crossing Snap Guard**:
   - When unwarped raw sample cuts are made without crossfades, optional **Snap to Zero-Crossing** nudges `sample_offset_frames` to the nearest zero-crossing within $\pm 64$ samples.

### 4.2 Hierarchical Adaptive, Triplet & Groove-Aware Grid

- **Dynamic Subdivision Scaling**: As `pixelsPerBeat` zooms from `4.0` to `4096.0`, the grid automatically transitions subdivision lines so adjacent lines remain `24 px – 80 px` apart:
  `8 Bars` $\to$ `4 Bars` $\to$ `2 Bars` $\to$ `1 Bar` $\to$ `1/2` $\to$ `1/4` $\to$ `1/8` $\to$ `1/16` $\to$ `1/32` $\to$ `1/64` $\to$ `1/128`.
- **Triplet Mode (`⌘3`)**: Switches subdivisions to `1/3T`, `1/6T`, `1/12T`, `1/24T`, `1/48T`.
- **Groove-Warped Grid Overlay**: When a track or project has an active `swing:` or `.vgroove` template (`#mpc60_62`, `#dilla`), subtle amber dashed lines show the **actual swung offbeat positions** ($\Delta t = \text{swing} \cdot \frac{2}{3} \cdot \text{step\_dur}$) so producers can visually align sample transients to the pocket!
- **Magnetic Snapping (`⌘4` toggle, `Alt` temporary bypass)**:
  - Clip boundaries, Razor cuts, and Warp Markers snap within an `8 logical pixel` radius to active grid lines, bar locators, playhead, or sibling clip edges (illuminating a vertical cyan alignment guide). Holding `Alt` during drag disables snapping for micro-sample placement.

---

## 5. Piecewise Elastic Warping (`crates/tonband/src/modules/warp/`)

Building directly on Track E.1 (`beats_granular.rs`, `complex_pv.rs`, `complex_pro.rs`), `WarpNode` pairs a **Piecewise Linear Warp Marker Map (`WarpMap`)** with **6 Studio Warp Algorithms**:

### 5.1 Piecewise `WarpMarker` Time Mapping (`warp_map.rs`)

A clip's `WarpMap` holds a sorted slice of $M \ge 2$ markers `[(B_0, n_0), (B_1, n_1), ..., (B_{M-1}, n_{M-1})]` mapping timeline beat $B_k$ (relative to clip start) to source sample frame $n_k$:

- For any beat $B \in [B_k, B_{k+1}]$, the exact target source sample frame and instantaneous local time-stretch ratio $r_k$ are:
  $$n_{\text{source}}(B) = n_k + \frac{B - B_k}{B_{k+1} - B_k} (n_{k+1} - n_k), \qquad r_k = \frac{(B_{k+1} - B_k) \cdot \frac{60}{\text{BPM}} \cdot f_s}{n_{k+1} - n_k}$$
- Dragging Warp Marker $k$ in the Flutter waveform editor modifies only the two adjacent segments $[B_{k-1}, B_k]$ and $[B_k, B_{k+1}]$, leaving all earlier and later transients 100% locked!

### 5.2 The 6 Distinct `WarpAlgorithmMode` Discriminants (`#[repr(u8)]`)

1. **`0: #beats` (`WarpAlgorithmMode::Beats` — `beats_granular.rs`)**: Preserves transient attack slices at $1.0\times$ speed after each detected `TransientOnset`, filling stretched gaps via Hann-windowed overlap-add (`TransientLoopMode::{Off, Forward, PingPong}`).
2. **`1: #tones` (`WarpAlgorithmMode::Tones` — `tones_psola.rs`)**: Pitch-synchronous overlap-add (PSOLA) tracking monophonic fundamental period $T_0$ via autocorrelation so grain windows lock to integer pitch cycles (never aliased to generic STFT!).
3. **`2: #texture` (`WarpAlgorithmMode::Texture` — `texture_cloud.rs`)**: 4-stream decorrelated Hann grain cloud with configurable `grain_size` (`10..250 ms`) and stochastic `flux` jitter (`0..100%`).
4. **`3: #repitch` (`WarpAlgorithmMode::RePitch` — `sinc_interp.rs`)**: Classic turntable/tape varispeed coupling pitch shift to $1 / r_k$ using `MipMappedSampleBuffer`'s 8-tap Kaiser-windowed sinc interpolator (`0` phase-vocoder latency, `< -65 dBFS` aliasing).
5. **`4: #complex` (`WarpAlgorithmMode::Complex` — `complex_pv.rs`)**: 2048-point STFT (`HOP = 512`, $4\times$ overlap) with Laroche & Dolson identity phase-locking around spectral peaks and transient phase reset.
6. **`5: #complex_pro` (`WarpAlgorithmMode::ComplexPro` — `complex_pro.rs`)**: Adds cepstral/ERB spectral-envelope extraction and whitening/re-coloring (`formant: 0.0..1.0`, `envelope: 0.0..1.0`) so vocals and polyphonic instruments pitch-shift $\pm 12\text{ semitones}$ and stretch $0.5\times .. 2.0\times$ without formant shifting.

---

## 6. Tona DSL & Bi-Directional AST Sync for Sample Workflows

Timeline audio clips and 16-slice choppers are first-class citizens in `tracks/*.tona`:

```tona
// tracks/05_vocal_chops.tona
let vox = AudioClip("samples/vocal_hook_128.wav",
  warp: #complex_pro,
  formant: 0.88,
  pitch: +2.st,
  gain: -1.5.db
)

let amen = Sample("samples/amen_174.wav").slice(16, filter_cutoff: 8500.hz)

vox  > out
amen > out

#drop(local_bars: 8, bpm: 128) {
  // Timeline audio clips with piecewise warp markers & non-destructive fades
  vox.clip(
    at: 0.beats,
    dur: 8.beats,
    offset: 0.beats,
    fade_in: 10.ms,
    fade_out: 25.ms,
    markers: [0.0->0.0, 2.04->2.0, 4.0->4.0, 7.92->8.0]
  )
  vox.clip(at: 8.beats, dur: 4.beats, offset: 4.beats, reverse: true, gain: 0.db)

  // 16-slice chopper pattern (synced with SamplerChopPanel)
  amen.chop([0, 1, 2*2, 3, 4.rev, 5, 6, 7*4, 8, 9, 10, 11, 12, 13, 14, 15.rev])
}
```

---

## 7. Exact Bar/Time Start, Stop, Seek & Multi-Machine Sync (`AudioRuntime`)

A critical failure mode in naive sequencers is that seeking to Bar 9 (`Beat 32.0`) only triggers events scheduled _at or after_ `Beat 32.0`, leaving any long `AudioClip` that started at Bar 1 (`at: 0.beats, dur: 64.beats`) silent!

Tona's `AudioRuntime::seek_to_beat_warm` (`crates/tonalang/src/runtime/live_control.rs`) handles mid-clip starting, stopping, and network sync deterministically:

1. **Mid-Clip Active Span Resolution**:
   - For any target seek position $B_{\text{target}}$ (specified as Bar.Beat.Sixteenth `9.1.1`, Beat `32.0`, or wall-clock seconds $t_{\text{sec}}$ integrated across the tempo map), Stage 1 scans all scheduled `AudioClip` and sustained MIDI events where `start_beat <= B_target < start_beat + dur_beats`.
   - Computes the exact elapsed clip beats $\Delta B = B_{\text{target}} - B_{\text{clip\_start}}$ and resolves the exact starting sample frame $n_{\text{source}}(\Delta B)$ via the clip's `WarpMap` (accounting for `reverse: true` as $N_{\text{total}} - n_{\text{source}}(\Delta B)$).
2. **2048-Sample STFT Phase-Vocoder Pre-Warm**:
   - For clips in `#complex` or `#complex_pro` mode, `WarpNode::seek_and_prime(n_source)` loads the preceding `2048` source samples $[n_{\text{source}} - 2048 .. n_{\text{source}}]$ into the STFT analysis ring and runs one warm FFT/IFFT overlap pass so frame `0` at $B_{\text{target}}$ has full amplitude and phase coherence (zero `2048`-sample fade-in hole).
3. **64-Sample $\cos^2 / \sin^2$ De-Clicked Transport State Machine**:
   - Stopping, pausing, or jumping during live playback applies a 64-sample ($1.33\text{ ms}$ @ $48\text{ kHz}$) $\cos^2(\frac{\pi k}{128})$ ramp-down on the outgoing audio stream and a $\sin^2(\frac{\pi k}{128})$ ramp-up at the new bar/beat position, guaranteeing zero speaker pops.
4. **Multi-Machine Sync Compatibility**:
   - Because $n_{\text{source}}(B)$ is a pure deterministic function of the shared beat clock $B$, any peer joining via **Ableton Link** or **WAN Quantized Peer Join** (`plan_quantized_peer_join`) lands on the exact same sample frame of every audio stem across machines.

---

## 8. Comprehensive Verification & Testing Matrix

1. `test_mid_clip_bar_seek_warped_vocal_matches_continuous_render`: Schedule an 8-bar `#complex_pro` warped clip from `0.0..32.0` beats; seek directly to `16.0` beats (`Bar 5.1.1`); assert output at `16.0..20.0` beats has `> 0.99` waveform correlation with a continuous render from `0.0` beats and zero initial silence hole.
2. `test_razor_split_slip_edit_and_2ms_crossfade_zero_discontinuity`: Split a $440\text{ Hz}$ stereo clip at an arbitrary non-zero-crossing sample, slip the right clip by $+317$ samples, and render across the junction; assert the automatic `2 ms` equal-power crossfade keeps $|\Delta^2 y[n]| < 10^{-3}$ (`<= -60 dBFS`).
3. `test_mipmap_waveform_pyramid_4_levels_and_spectral_rgb_accuracy`: Feed a composite signal ($60\text{ Hz}$ sine in bar 1, $1\text{ kHz}$ sine in bar 2, $8\text{ kHz}$ sine in bar 3) into `MipmapWaveformPyramid`; assert `min_peak`/`max_peak`/`rms` match analytical values at levels `1:1`, `1:16`, `1:256`, `1:4096` and `spectral_rgb_flags` dominance switches cleanly from `Low` $\to$ `Mid` $\to$ `High`.
4. `test_multitake_loop_recording_and_swipe_comp_ast_generation`: Record 3 loop passes into `RecordingWorker`, comp segments `[0..4]` from Take 1 and `[4..8]` from Take 3; assert `tracks/*.tona` updates with the two `clip(...)` calls and `4 ms` crossfade.
