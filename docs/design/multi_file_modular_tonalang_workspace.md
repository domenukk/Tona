# Multi-File Modular Tona Workspace & Incremental AST Lens Architecture

**Status:** Canonical Specification (`Track Group S` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates:** `crates/tonalang/src/evaluator/modules.rs`, `crates/tonalang/src/workspace/`, `crates/tonalang/src/lens/workspace.rs`, `crates/tonalang/src/runtime/wire_crossfade.rs`
**Related Docs:** [`invisible_code_and_integrated_tona_editor.md`](./invisible_code_and_integrated_tona_editor.md), [`sota_ableton_collab_daw_master_design.md`](./sota_ableton_collab_daw_master_design.md)

---

## 1. Executive Overview & Architectural Unification

As compositions scale from short sketches to multi-track studio productions and 55-minute multi-movement works, a single monolithic `.tona` file creates cognitive clutter, full-graph recompilation overhead, and multi-user merge contention. Conversely, moving track routing and musical state out of `.tona` into opaque JSON files breaks Tona's foundational invariant: **The `.tona` code IS the Single Source of Truth**.

**Tona Multi-File Modular Workspace (`TonaWorkspace`)** unifies the graphical multi-track DAW directly with Tona's native module system (`crates/tonalang/src/evaluator/modules.rs`):

1. **Zero-Intermediary `.tona` Single Source of Truth**:
   - `main.tona` is the canonical root script of the project. It declares the master reference clock (`bpm:`), global key/scale, master bus & send/return FX chains, `import "tracks/<slug>.tona" as <track_id>` statements, and the top-level song `arrange [...]` / Session `scene` matrix.
   - Each track lives in its own clean, self-contained module file (`tracks/01_drums.tona`, `tracks/02_sub_bass.tona`, `tracks/03_chords.tona`, `tracks/04_vocal_chops.tona`).
   - `project.json` (`ProjectManifest`) stores **strictly non-DSP workspace metadata** (UI docking layout preset, custom track colors/icons, viewport zoom coordinates, `.vstem` freeze cache hashes, and hardware I/O port bindings)—and is 100% optional when opening a bare directory containing `main.tona`!
2. **Automatic Audio-Graph Namespacing (`ModuleScopeSnapshot`)**:
   - Powered by `crates/tonalang/src/evaluator/modules.rs`, importing `import "tracks/02_sub_bass.tona" as bass` captures a `ModuleScopeSnapshot` before evaluating the track file and automatically namespaces every declared node (`sub_osc` $\to$ `bass__sub_osc`, `sub_filter` $\to$ `bass__sub_filter`) and section (`#drop` $\to$ `bass__drop`, exported as `bass.drop`) so sibling tracks never collide even if two tracks both declare `let filter = LadderFilter { ... }`.
3. **Sub-150 µs Incremental Track Recompilation & 2 ms Click-Free Hot-Swap**:
   - Editing a knob or note on Track 2 (`tracks/02_sub_bass.tona`) re-parses and re-evaluates **only** `02_sub_bass.tona` using cached `ModuleScopeSnapshot`s for all other tracks, splicing the updated `bass__*` nodes and events into `CompiledGraph` in `< 150 µs` and crossfading modified audio wires over `2 ms` (`WireCrossfadeRamp`, $w_{\text{old}}^2 + w_{\text{new}}^2 = 1.0$) with zero interruption to active voices or reverb tails on other tracks.

---

## 2. Canonical Directory Layout & `.tona` Package Structure

```
my_project/ (or compressed inside `my_project.vibe` Zstd TAR bundle)
├── main.tona                 # Canonical entry script: master clock, imports, bus routing, arrangement
├── tracks/                 # Modular per-track Tona files (1 file per DAW track lane)
│   ├── 01_drums.tona         # DrumRack / step matrix, per-pad chokes, parallel drum bus compression
│   ├── 02_sub_bass.tona      # Sub synth, 1V/oct ZDF ladder filter, kick sidechain ducking
│   ├── 03_chords.tona        # Rhodes / PolySynth voicings, voice leading, chorus & send routing
│   ├── 04_acid_lead.tona     # TB-303 Diode ladder synth, per-step param locks, ping-pong delay
│   └── 05_vocal_chops.tona   # Timeline AudioClips, #complex_pro warp markers, 16-slice chopper
├── lib/                    # Optional shared motifs, custom synth patches, or groove templates
│   └── motifs.tona
├── samples/                # Recorded takes, imported WAV/FLAC stems, and extracted .vgroove files
│   ├── amen_174.wav
│   └── rec_vocal_take_01.flac
├── vstems/                 # Content-addressed 24-bit FLAC frozen VST stems (<sha256>.vstem)
├── comments/               # Spatial/temporal comment threads & warm-pre-rolled 1-bar audio previews
│   ├── threads.json
│   └── previews/
├── history/                # Append-only Write-Ahead Log & branching Undo/Revision DAG
│   └── session_journal.wal.jsonl
└── project.json            # Optional UI/window/color/hardware-routing manifest (auto-generated if absent)
```

---

## 3. Canonical Multi-File Tona Syntax (`main.tona` & `tracks/*.tona`)

### 3.1 `main.tona` (Master Entry Script, Imports, Send Busses & Global Arrangement)

Following the **Global Reference Clock Law** (`crates/tonalang/src/evaluator/modules.rs`), `main.tona` establishes the master reference `bpm`, `root`, and `scale`, imports each track module, wires inter-track sidechains and auxiliary send busses, and defines the master arrangement:

```tona
// main.tona — Master Bus, Track Imports & Song Arrangement
bpm: 128
root: F
scale: #minor

// Import modular tracks (each automatically namespaced via ModuleScopeSnapshot)
import "tracks/01_drums.tona" as drums
import "tracks/02_sub_bass.tona" as bass
import "tracks/03_chords.tona" as chords
import "tracks/05_vocal_chops.tona" as vocals

// Shared Auxiliary Return Busses
let space_reverb = Reverb { room_size: 0.86, damping: 0.32, mod_rate: 0.45.hz, mod_depth: 0.35 }
let tape_delay   = PingPongDelay { time: 3/16, feedback: 0.48, mix: 1.0 }
space_reverb > out
tape_delay   > out

// Cross-Track Sidechain & Aux Send Routing
drums.kick > bass.duck.sidechain
chords.bus.send(space_reverb, 0.28)
vocals.bus.send(tape_delay, 0.35)

// Live / Offline GPU Visualizer Tap (auto-pruned when VIDEO_OUT = 0)
let visuals = VideoOut { preset: #cyberpunk_default, spectrum_mode: #bars_bottom, bloom: 0.65 }
drums.kick >> visuals.stem(1)
bass.bus   >> visuals.stem(2)
chords.bus >> visuals.stem(3)
vocals.bus >> visuals.stem(4)

// Master Song Arrangement Timeline
arrange [
  drums.intro  + chords.intro,
  drums.build  + bass.build  + chords.build  + vocals.tease,
  drums.drop   + bass.drop   + chords.drop   + vocals.drop,
  drums.outro  + chords.outro
]
```

### 3.2 `tracks/02_sub_bass.tona` (Self-Contained Track Module)

```tona
// tracks/02_sub_bass.tona — Track 2: Sub Bass
/// @track_name: "Sub Bass"
/// @track_color: "#2DD4BF"

use "stdlib/instruments/reese_sub.tona" as preset_reese

let sub_osc = Synth {
  waveform: #saw,
  sub_level: 0.85,
  legato: true,
  glide: 35.ms,
  filter_type: #ladder24,
  cutoff: 420.hz,
  resonance: 0.55,
  filter_adsr: [2.ms, 160.ms, 0.15, 90.ms],
  filter_env_amount: 28.0,
  vel_to_cutoff: 24.0
}

export const duck = Compressor {
  threshold: -18.db,
  ratio: 4.5,
  attack: 3.ms,
  release: 65.ms,
  sc_hpf_hz: 90.hz
}

export const bus = Bus(gain: -1.5.db, pan: 0.0)
sub_osc > duck > bus > out

#build(local_bars: 8, bpm: 128) {
  sub_osc.cutoff(from: 180.hz, to: 1400.hz, curve: #exp, dur: 8.bars)
  sub_osc.play([F1*2, ., F1, Ab1, ., Bb1*2, C2], vel: 0.85)
}

#drop(local_bars: 16, bpm: 128) {
  sub_osc.cutoff(from: 1400.hz, to: 680.hz, curve: #exp, dur: 16.bars)
  sub_osc.play([F1@1.0, F1@0.78, Ab1@0.92, F1@0.70, Bb1->C2@0.95, Eb2@0.88])
}
```

---

## 4. `TonaWorkspaceLens`: Cross-File Byte-Exact AST Projection

`TonaWorkspaceLens` (`crates/tonalang/src/lens/workspace.rs`) extends `TonaDocumentLens` across the entire multi-file import graph:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSpanRef {
    /// Compact integer ID indexing into `TonaWorkspace::files`.
    pub file_id: u16,
    /// Workspace-relative POSIX path, e.g. `"tracks/02_sub_bass.tona"` or `"main.tona"`.
    pub relative_path: CompactIdent,
    /// Exact UTF-8 byte and line/column span within that file.
    pub span: ByteSpan,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TonaWorkspaceLens {
    pub manifest: ProjectManifest,
    pub master_lens: TonaDocumentLens,
    pub track_lenses: BTreeMap<CompactIdent, TonaDocumentLens>,
    /// Maps namespaced graph node IDs (e.g. `"bass__sub_osc"`) back to `(track_id, local_ident, FileSpanRef)`.
    pub node_origin_map: HashMap<CompactIdent, NodeOriginRef>,
    /// Cross-track audio, sidechain, send, and modulation connections declared in `main.tona`.
    pub inter_track_routes: Vec<InterTrackRouteLens>,
    pub diagnostics: Vec<WorkspaceDiagnostic>,
}
```

### 4.1 Non-Destructive Multi-File Surgical Mutations

Every GUI operation in the Flutter DAW resolves through `node_origin_map` to a targeted `FileSpanRef`:

1. **Device Knob / Mixer Fader Edit**:
   - Turning `Cutoff` on Track 2 (`bass`) resolves `"bass__sub_osc"` $\to$ `FileSpanRef("tracks/02_sub_bass.tona", bytes 214..220)` and rewrites `"420.hz"` $\to$ `"680.hz"` in `tracks/02_sub_bass.tona`.
   - Turning Track 2's Mixer Fader resolves `"bass__bus"` $\to$ `gain: -1.5.db` in `tracks/02_sub_bass.tona`.
2. **Adding / Deleting / Reordering Tracks in the DAW**:
   - Clicking `+ Add MIDI Track` or dragging a `.wav` file onto an empty lane creates `tracks/06_new_track.tona` from a clean template, inserts `import "tracks/06_new_track.tona" as track_06` into `main.tona`, and appends the track metadata to `project.json`.
3. **Cross-Track Sidechain & Send Assignment**:
   - Selecting `Sidechain: Drums -> Kick` in Track 2's Compressor card surgically inserts `drums.kick > bass.duck.sidechain` into `main.tona`.

---

## 5. Incremental Sub-Graph Recompilation & Click-Free Hot-Swap

```mermaid
flowchart LR
    Edit["Surgical Edit in `tracks/02_sub_bass.tona`"] --> HashCheck{"BLAKE3 File Hash Changed?"}
    HashCheck -->|Yes: Only `02_sub_bass.tona`| ParseTrack["Re-Lex & Re-Parse `02_sub_bass.tona` (~35 µs)"]
    HashCheck -->|No: Cached| ReuseCache["Reuse Cached `ModuleScopeSnapshot` (0 µs)"]
    ParseTrack --> EvalSub["Evaluate `02_sub_bass` Scope & Namespace `bass__*` (~60 µs)"]
    ReuseCache --> Splice["Splice `bass__*` Nodes & Events into `CompiledGraph` (~40 µs)"]
    EvalSub --> Splice
    Splice --> DiffSwap["`AudioRuntime::load_graph` Structural Diff & 2ms `WireCrossfadeRamp`"]
```

1. **Per-Module AST & Snapshot Cache**:
   - `TonaWorkspace` caches `(blake3::Hash, Arc<Program>, Arc<ModuleScopeSnapshot>)` for every imported `.tona` file.
   - When `tracks/02_sub_bass.tona` changes, `01_drums.tona`, `03_chords.tona`, and `05_vocal_chops.tona` are **not re-parsed or re-evaluated**.
2. **State-Preserving Structural Graph Diff (`Track O.2`)**:
   - `AudioRuntime::load_graph` diffs the updated `SerializedGraph` against active `AudioThreadState` nodes.
   - Unchanged nodes keep 100% of their internal delay lines, FDN reverb tanks, phase accumulators, and active voice envelopes.
   - Parameter updates are dispatched via smooth `AudioCommand::UpdateParam` (`5 ms` smoother), and any modified wire topology transitions via `WireCrossfadeRamp` (`2 ms` equal-power $\cos(\frac{\pi}{2}\tau) / \sin(\frac{\pi}{2}\tau)$).

---

## 6. Verification & Quality Gates

1. `test_workspace_incremental_track_edit_under_200us_and_preserves_reverb_tails`: Edit a parameter in `tracks/02_sub_bass.tona` inside a 6-track workspace while `space_reverb` is ringing on `main.tona`; assert incremental compilation takes `< 200 µs` and `space_reverb` output exhibits zero discontinuity (`< -80 dBFS` error vs unedited run).
2. `test_workspace_lens_namespaced_node_lookup_and_surgical_file_isolation`: Mutate a piano roll note on `chords` (`03_chords.tona`) and a drum step on `drums` (`01_drums.tona`) concurrently; assert each surgical edit modifies only its respective file on disk and preserves all comments.
3. `test_workspace_add_track_and_cross_track_sidechain_insertion`: Invoke `TonaWorkspace::spawn_track("lead", "PolySynth")` and `wire_sidechain("drums.kick", "lead.comp")`; assert `tracks/06_lead.tona` is created, `main.tona` gains the `import` and `drums.kick > lead.comp.sidechain` pipe, and the compiled `AudioGraph` contains the sidechain edge.
