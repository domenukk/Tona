# Advanced Producer Workflows: Groove Pool (`.vgroove`), Touch/Latch Bézier Automation, Retroactive Capture MIDI & 16-Macro Parallel Racks

**Status:** Canonical Specification (`Track Group AL` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates & Packages:** `crates/tonalang/src/automation_shape.rs`, `crates/tonalang/src/theory/`, `crates/tonalang/src/runtime/`, `crates/tonband/src/modules/`, `tona/lib/src/features/arranger/`
**Related Docs:** [`sample_manipulation_warping_and_timeline_audio_clips.md`](./sample_manipulation_warping_and_timeline_audio_clips.md), [`dsp_modules_plugin_hosting_and_audio_engine.md`](./dsp_modules_plugin_hosting_and_audio_engine.md), [`keyboard_shortcuts_navigation_and_ergonomics.md`](./keyboard_shortcuts_navigation_and_ergonomics.md)

---

## 1. Executive Overview & Essential Producer Quality-of-Life Systems

To match and surpass the everyday production speed of **Ableton Live 12**, **Bitwig Studio 5**, and **FL Studio 24**, a DAW must solve the subtle workflow bottlenecks that separate an academic synth engine from a hit-making studio environment:

1. **Hardware Groove Pool & Audio Transient `.vgroove` Extraction**:
   - Unifies `Evaluator::compute_swung_beat` (`Track F.5`) with classic hardware swing profiles (`#mpc60_62`, `#mpc3000_66`, `#sp1200`, `#dilla`) and 1-click **Extract Groove from Audio Clip** (`detect_transients_spectral_flux` $\to$ `.vgroove`).
2. **Foldable Multi-Parameter Bézier Automation Lanes (`A` Hotkey)**:
   - Backed by `crates/tonalang/src/automation_shape.rs` and `Engine` sample-accurate `AutomationBuffer` slices (`Track A.3`), supporting real-time **Touch** (`100 ms` release return ramp), **Latch**, **Write**, and **Read** automation recording modes.
3. **Retroactive 5-Minute MIDI & Pad Capture (`Capture MIDI`, `⇧⌘C`)**:
   - Lock-free 32,768-event circular `RetroactiveMidiCaptureBuffer` on `AudioRuntime` that records improvised keyboard/pad jamming even when transport is stopped or Record (`F9`) is disarmed, estimating tempo and writing a clean `.play([...])` clip in 1 click.
4. **16-Macro Multi-Target Racks & Parallel Mid/Side + 3-Band Frequency Splitters (`MacroRackNode`)**:
   - Ableton/Bitwig-grade Effect and Instrument Racks with 16 Macro knobs (`min`, `max`, `inverted`, `curve` per target) and phase-coherent parallel chains (`ParallelSum`, `MidSideSplit`, 24 dB/oct Linkwitz-Riley `Multiband3WaySplit`, and continuous `ChainSelectorMorph`).
5. **1-Click "Slice to 128-Pad Drum Rack" & Background 4-Stem ML Demuxing**:
   - Converts any breakbeat or vocal phrase into a playable `DrumRackNode` (`Track W.1`) with per-slice choke groups and `2 ms` anti-click envelopes, or demuxes a full stereo mix into `Vocals`, `Drums`, `Bass`, and `Other` timeline tracks via background worker pool (`dj_stems.rs`).
6. **Zero-Data-Loss WAL Crash Recovery & Non-Destructive Branching Undo DAG**:
   - Every edit appends to `history/session_journal.wal.jsonl` and records a node in the `CollabSession` Revision DAG (`Track T.2`), so undoing and trying a new musical direction never erases previous creative branches.

---

## 2. Groove Pool & Audio Transient `.vgroove` Extraction (`crates/tonalang/src/theory/`)

### 2.1 Canonical Groove Template Representation (`.vgroove`)

A `GrooveTemplate` defines a periodic 16-step (1-bar) or 32-step (2-bar) grid deformation vector:

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrooveTemplate {
    pub id: CompactIdent,
    pub length_steps: u8, // 16 or 32 (at 1/16th note resolution)
    /// Per-step timing offset in fractional 16th-note beats [-0.45, +0.45].
    pub timing_offsets_16ths: [f32; 32],
    /// Per-step multiplicative velocity contour [0.10, 1.50].
    pub velocity_weights: [f32; 32],
    /// Random Gaussian micro-jitter standard deviation (in ms).
    pub random_jitter_ms: f32,
}
```

When applied to a track (`groove: #mpc60_62` or `groove: "grooves/amen_pocket.vgroove"` with `groove_amount: 0.0..1.0` and `groove_vel: 0.0..1.0`), every scheduled event at step index $k$ is shifted by:
$$B_{\text{swung}} = B_{\text{grid}} + \text{groove\_amount} \cdot \Delta B_{k \bmod L} \cdot \text{step\_dur}, \qquad v_{\text{swung}} = \text{clamp}\!\big(v_{\text{raw}} \cdot \text{lerp}(1.0, w_{k \bmod L}, \text{groove\_vel}),\; 0.01,\; 1.0\big)$$

### 2.2 Extracting `.vgroove` from Any Audio Loop

1. Right-clicking any timeline `AudioClip` $\to$ **Extract Groove to Pool**:
2. `detect_transients_spectral_flux` (`Track Y.1`) locates all transient onsets $n_i$ inside the clip.
3. Each onset is paired with its nearest 16th-note grid slot $k = \text{round}(B(n_i) \cdot 4)$, recording the residual timing deviation $\Delta B_k = B(n_i) - k / 4$ and normalized RMS peak $w_k$.
4. The resulting `GrooveTemplate` is saved to `samples/<clip>_groove.vgroove` and appears in the Groove Pool dropdown and adaptive grid overlay (`Track AH.2`).

---

## 3. Foldable Multi-Parameter Bézier Automation Lanes (`automation_shape.rs`)

Pressing `A` on the Arrangement Timeline unfolds nested automation sub-lanes beneath each track:

1. **Tona Multi-Point Breakpoint Envelope Syntax**:
   - Backed by `crates/tonalang/src/automation_shape.rs` (`RampShape::{Linear, Exp(tension), Log(tension), SCurve, StepHold}`) and evaluated per sample into `Engine` `AutomationBuffer` slices (`Track A.3`):
     ```tona
     #drop(local_bars: 8, bpm: 128) {
       sub_osc.cutoff.envelope([
         0.beats -> 180.hz,
         4.beats -> 2400.hz #exp(0.65),
         6.beats -> 420.hz  #s_curve,
         8.beats -> 1200.hz #step
       ])
     }
     ```
2. **Real-Time Automation Recording Modes**:
   - **`Read`**: Follows the `.envelope([...])` curve without recording manual tweaks.
   - **`Touch` (Default for Live Mixing)**: The instant the producer touches a knob/fader (`TouchStart`), live movements record breakpoints into the envelope; when released (`TouchEnd`), the parameter ramps smoothly back to the existing automation curve over a configurable **`100 ms` cosine return window**.
   - **`Latch`**: Begins recording on `TouchStart` and holds the final value after `TouchEnd` until transport stops.
   - **`Write`**: Continuously overwrites the automation lane for the duration of playback.
   - **Douglas-Peucker Curve Simplification**: On `TouchEnd` / transport stop, recorded 60 Hz gesture points are simplified via tension-fitting into a concise, human-readable `.envelope([...])` AST array (`<= 2` points per bar for smooth sweeps).

---

## 4. Retroactive 5-Minute `Capture MIDI` (`⇧⌘C`)

Every producer has experienced playing a magic chord progression or drum fill while noodling with transport stopped—only to realize Record wasn't armed:

1. **Always-On Lock-Free Ring Buffer (`RetroactiveMidiCaptureBuffer`)**:
   - `AudioRuntime` maintains a pre-allocated 32,768-slot ring buffer of `CapturedMidiEvent { monotonic_us: u64, engine_beat_if_running: Option<f64>, track_id_hash: u64, event: TimedMidiEvent }` covering the last 5+ minutes of live input across all armed/focused tracks (`0` heap allocations).
2. **1-Click `Capture MIDI` (`⇧⌘C` or Top Bar `[⏪ Capture MIDI]` Button)**:
   - **Case A (Transport Was Playing)**: Slices the trailing phrase `[B_start .. B_end]` aligned to bar boundaries, quantizes note starts/durations into Tona tokens (`[C4@0.9, Eb4*2, ...]`), and inserts the `.play([...])` call into the active section of `tracks/<track>.tona`.
   - **Case B (Transport Was Stopped — Free Improvisation)**: Computes the inter-onset interval (IOI) histogram of the captured timestamps $t_i$ (`60..180 BPM`), estimates the played tempo $\widehat{\text{BPM}}$ and downbeat $t_0$, sets project `bpm` if the project is empty, and drops the quantized clip onto Bar 1!

---

## 5. 16-Macro Multi-Target Racks & Parallel Chain Splitters (`MacroRackNode`)

```
+----------------------------------------------------------------------------------------------------------+
|                                   16-MACRO PARALLEL RACK (`MacroRackNode`)                               |
+------------------------------------+---------------------------------------------------------------------+
| 16 MACRO KNOBS (Multi-Target)      | PARALLEL CHAIN ROUTING MODES                                        |
| [Macro 1: "Drop Energy" = 0.75]    | - `ParallelSum`: Dry Chain + Wet FX Chain summed at unity           |
|  ├─► Filter Cutoff (200Hz -> 12kHz)| - `MidSideSplit`: Chain 1 = Mid (M=(L+R)/√2), Chain 2 = Side (L-R)  |
|  ├─► Reverb Mix    (0.45  -> 0.05) | - `Multiband3WaySplit`: 24dB/oct Linkwitz-Riley (Low / Mid / High)  |
|  └─► Dist Drive    (1.0   -> 3.2)  | - `ChainSelectorMorph`: Equal-power crossfade across Chains 1..16   |
+------------------------------------+---------------------------------------------------------------------+
```

- **Inverted & Bounded Multi-Target Macros**: Turning a single Macro knob (`Macro 1: "Wash -> Drop"`) clockwise can simultaneously open the lowpass filter (`200 Hz -> 12 kHz`), increase distortion drive (`1.0 -> 3.0`), and **pull down** the reverb tail (`0.60 -> 0.08`, `inverted: true`) so drops hit dry and tight with 1 knob!
- **Phase-Coherent 3-Band Linkwitz-Riley Crossover (`Multiband3WaySplit`)**: Uses matched 4th-order (24 dB/oct) Linkwitz-Riley allpass-compensated crossovers at $f_{\text{low}} = 120\text{ Hz}$ and $f_{\text{high}} = 2500\text{ Hz}$ so summing the 3 parallel chains (`Low` mono sub, `Mid` chorus/saturation, `High` shimmer) reconstructs flat magnitude and phase across $20\text{ Hz}..20\text{ kHz}$ (`< 0.05 dB` ripple).

---

## 6. Verification & Quality Gates

1. `test_groove_extraction_from_audio_loop_and_application_to_midi_track`: Synthesize a 1-bar drum loop with $+14\text{ ms}$ swung even 16th notes; extract `.vgroove` via `GrooveTemplate::extract_from_audio_clip`; apply to a straight 16th-note synth pattern and assert rendered synth note onsets match the drum loop onsets within `< 0.5 ms`.
2. `test_automation_touch_mode_100ms_release_return_and_douglas_peucker_ast`: Record a 2-bar cutoff sweep in `Touch` mode, release at Beat `4.0`, and verify the parameter smoothly returns to baseline over `100 ms` (`4,800` samples @ 48 kHz) with zero clicks and writes a compact `.envelope([...])` statement into `tracks/*.tona`.
3. `test_retroactive_capture_midi_while_stopped_estimates_tempo_and_writes_clip`: Feed 8 quarter-note chords spaced by `500 ms` (`120.0 BPM`) into `RetroactiveMidiCaptureBuffer` while transport is stopped; invoke `capture_retroactive_midi` (`⇧⌘C`) and assert estimated tempo is `120.0 ± 0.2 BPM` and a 2-bar `.play([...])` sequence is written to the active track file.
4. `test_macro_rack_multiband_3way_linkwitz_riley_flat_reconstruction`: Pass a unit impulse through `MacroRackNode` in `Multiband3WaySplit` mode with unity dry chains on Low, Mid, and High; assert the summed output magnitude response is flat within `± 0.05 dB` across `20 Hz .. 20 kHz`.
