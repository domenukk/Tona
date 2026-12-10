# Tona Compiler Diagnostics Reference

> **Normative Reference**: Strongly-typed `DiagnosticCode` enum in `crates/tonalang/src/types/diagnostics.rs`

Tona uses machine-readable diagnostic codes for all structural, semantic, and asset errors.
Diagnostics carry 1-based source positions, severity levels, actionable error messages, and stable codes.

### `MissingSampleFile`

- **Category:** Asset Resolution
- **Severity:** `error`
- **Summary:** An audio sample path referenced by `Sample(...)`, `Audio(...)`, or `.slice(...)` could not be resolved on disk.

#### Example Trigger

```tona
// Non-existent sample file:
brk = Sample("nonexistent_breakbeat.wav").slice(16)
```

#### Remediation

Verify that the sample file exists at the specified relative path. Tona resolves relative paths against:
1. `<project_dir>/` and `<project_dir>/audio/`
2. `<project_dir>/.tona/samples/`
3. Workspace bundled assets at `assets/samples/`

---

### `SoloInMixBlock`

- **Category:** Arrangement & Mix Invariants
- **Severity:** `error`
- **Summary:** The `solo` keyword or modifier was used inside a compositional `mix { }` block.

#### Example Trigger

```tona
kick = Drum(#kick)
mix {
    kick -3db solo  // Rejected: solo cannot be persisted in shared mix blocks
}
```

#### Remediation

`solo` is session-local live audition state and is never persisted into shared `.tona` files.
To silence tracks in a shared mix, use `mute`. To audition soloed tracks during live performance,
use the live transport audition bus or runtime solo controls.

---

### `DuplicateSectionLength`

- **Category:** Multi-File Workspace Composition
- **Severity:** `error`
- **Summary:** More than one workspace file declares an explicit bar or beat length for the same `#section` identifier.

#### Example Trigger

```tona
// In main.tona:
#verse 4bars { }

// In tracks/bass.tona:
#verse 4bars {  // Rejected: section length was already declared in main.tona
    bass [C2 _ _ _]
}
```

#### Remediation

Declare each `#section` duration once in `main.tona` (e.g. `#verse 4bars { }`) and write
length-less `#verse { ... }` part blocks in secondary lane files (`tracks/<track>.tona`).

---

### `DuplicateTrackBinding`

- **Category:** Multi-File Workspace Composition
- **Severity:** `error`
- **Summary:** Two workspace files declare the same track or voice identifier without scoping.

#### Example Trigger

```tona
// In drums.tona:
kick = Drum(#kick)

// In bonus_drums.tona:
kick = Saw(cutoff: 80hz)  // Collision: track name 'kick' already declared
```

#### Remediation

Rename one of the track declarations to a unique name (e.g. `kick_sub`) or import the existing
voice definition using the `use` declaration.

---

### `SongRowOutsideOwningFile`

- **Category:** Multi-File Workspace Composition
- **Severity:** `error`
- **Summary:** A `song` track row or lane targets a track that is declared in another workspace file.

#### Example Trigger

```tona
// In tracks/bass.tona:
bass = Saw(cutoff: 320hz)

// In main.tona:
song {
    bass  5  #drop  // Rejected: bass rows live in tracks/bass.tona
}
```

#### Remediation

Move the row into the `song { }` block of the file that declares the track
(`tracks/bass.tona`). Each lane file owns its own clips and lanes.

---

### `SongStructureOutsideMain`

- **Category:** Multi-File Workspace Composition
- **Severity:** `error`
- **Summary:** A `song` section row, `marker`, `loop` row or `bpm` / `meter` lane appears in a file other than `main.tona`.

#### Example Trigger

```tona
// In tracks/bass.tona:
song {
    #drop x2          // Rejected: section rows live in main.tona
    marker 5 "Drop"   // Rejected: markers live in main.tona
}
```

#### Remediation

Write section rows, markers, the loop region and `bpm` / `meter` lanes in the `song { }` block of
`main.tona`. Lane files only hold rows and lanes for their own track.

---

### `DuplicateMixRow`

- **Category:** Arrangement & Mix Invariants
- **Severity:** `error`
- **Summary:** Two `mix { }` rows across the workspace set the same channel.

#### Example Trigger

```tona
// In tracks/bass.tona:
mix {
    bass  -4db
}

// In main.tona:
mix {
    bass  -6db  // Rejected: bass already has a mix row
}
```

#### Remediation

Keep exactly one `mix` row per channel. A lane's row belongs in its own file
(`tracks/bass.tona`); buses, returns and `master` belong in `main.tona`.

---

### `BarLineMisplaced`

- **Category:** Patterns & Harmony
- **Severity:** `error`
- **Summary:** The steps before a `|` do not add up to whole bars.

#### Example Trigger

```tona
#verse 2bars {
    lead [C4 _ D4 _ | E4 _ _ _]  // Error: first bar has only 4 16th-steps (1 beat), not 1 bar (4 beats)
}
```

#### Remediation

Ensure the pattern steps between `|` bar lines sum to complete bars according to the active meter (e.g. 16 16th-steps per 4/4 bar).

---

### `ProgressionLoopsInSection`

- **Category:** Patterns & Harmony
- **Severity:** `error`
- **Summary:** A pattern with two or more chord roots is shorter than its section and has no explicit `* n`.

#### Example Trigger

```tona
#chorus 8bars {
    pad [Fm:1bar Db:1bar]  // Error: 2-chord progression (2 bars) loops implicitly in an 8-bar section
}
```

#### Remediation

When a multi-chord progression is shorter than its section, make the repetition explicit with `* n` (e.g. `pad [Fm:1bar Db:1bar] * 4`).

---

### `HarmonyLengthMismatch`

- **Category:** Patterns & Harmony
- **Severity:** `error`
- **Summary:** A `harmony` timeline neither equals nor (with explicit `* n`) divides its song or section length.

#### Example Trigger

```tona
#chorus 8bars {
    harmony [Fm:1bar Db:1bar Ab:1bar]  // Error: 3-bar harmony does not divide 8-bar section
}
```

#### Remediation

Ensure the `harmony` timeline length equals the section length or divides it with an explicit repetition multiplier `* n`.

---

### `HarmonyIsNotATrack`

- **Category:** Patterns & Harmony
- **Severity:** `error`
- **Summary:** `harmony` is declared, mixed, routed or given a device chain like an instrument.

#### Example Trigger

```tona
mix {
    harmony 0db  // Error: harmony is a chord timeline, not an audio track
}
```

#### Remediation

`harmony` is a symbolic chord timeline for harmonizers and pitch locks. It cannot be mixed, routed, or given device chains like an instrument.

---

### `HarmonicRhythmMismatch`

- **Category:** Patterns & Harmony
- **Severity:** `warning`
- **Summary:** Two pitched parts in one section change chord root on different grids; parts that read `harmony` are exempt.

#### Example Trigger

```tona
#verse 4bars {
    bass [F1:1bar Db1:1bar]
    lead [F4:2beats C5:2beats Db5:4beats]  // Warning: changes chord root on a different grid
}
```

#### Remediation

Align harmonic root changes to a common grid across pitched tracks, or follow `harmony` via `.follow(harmony, [...])` to ensure coherent progression.

---

### `LyricCountMismatch`

- **Category:** Voice & Lyrics
- **Severity:** `error`
- **Summary:** A lyric line's syllable count differs from its pattern's note onsets (reported per bar).

#### Example Trigger

```tona
lead = Voice()
#verse 1bar {
    lead [C4 D4 E4 G4]
        "Hel-lo beau-ti-ful"  // Error: 5 syllables for 4 note onsets
}
```

#### Remediation

Ensure the syllable count in each bar matches the number of note onsets (excluding rests `_` and ties `~`). Split multi-syllable words with `-` and use `_` in lyrics for melisma notes.

---

### `LyricWithoutVoice`

- **Category:** Voice & Lyrics
- **Severity:** `error`
- **Summary:** A lyric line follows a pattern on a track that is not a `Voice`.

#### Example Trigger

```tona
synth = Saw()
#verse 1bar {
    synth [C4 D4 E4 G4]
        "Hel-lo world"  // Error: lyric line following non-Voice track
}
```

#### Remediation

Lyric lines can only follow pattern statements on tracks instantiated with `Voice(...)`.

---

### `ModelNotInstalled`

- **Category:** Voice & Lyrics
- **Severity:** `error`
- **Summary:** A `Voice` names a neural `model:` (`#flm`, `#pocket_tts`, `#flm_rvq`, `#edge0`) this host lacks, with no fresh frozen stem, installed `fallback:`, or `--missing=ignore|replace` override (`SPEC.md` §21.2).

#### Example Trigger

```tona
singer = Voice(model: #flm)          // Error when #flm / #pocket_tts / #flm_rvq weights are absent
lead   = Voice(model: #edge0)        // Error when TechSinger/RVQ checkpoint is not installed
```

#### Remediation

Download pinned model weights via `tona-render --pull-models` (or set `$FLM_MODEL_DIR` / `$FLM_VOICE_MODEL`), cache verified weights in browser OPFS, embed frozen stems (`--freeze`), or specify an explicit `Voice(model: #flm, fallback: #formant)`.

---

### `RemovedSpelling`

- **Category:** Patterns & Harmony
- **Severity:** `error`
- **Summary:** A removed legacy spelling (SPEC.md Appendix B) was used instead of the canonical single-dialect syntax.

#### Example Trigger

```tona
singer = Voice(model: #tts)  // Rejected: removed Appendix B spelling
```

#### Remediation

Run 'tona-fmt --fix' or replace the removed spelling with its canonical SPEC.md equivalent.

---

### `AudioFeedbackLoop`

- **Category:** Arrangement & Mix Invariants
- **Severity:** `error`
- **Summary:** An audio routing pipe connects a node to itself or closes a zero-delay audio feedback cycle.

#### Example Trigger

```tona
lead = PolySynth(waveform: #saw)
lead -> lead  // Error: direct self-loop audio routing
```

#### Remediation

Remove the cyclic `->` pipe or use a built-in feedback effect (such as `Delay(feedback: ...)`) instead of wiring a node back into itself.

---

### `ClampedParameter`

- **Category:** Parameters & Modulation
- **Severity:** `warning`
- **Summary:** A literal argument lies outside its parameter's listed engine range, so the engine clamps it and the value does not take effect as written.

#### Example Trigger

```tona
sub  = SubBass(pitch: -12)            // Warning: pitch is a frequency ratio; -12 clamps to 0.0001
keys = Saw(attack: -5ms)              // Warning: a time cannot be negative
lead = Saw().chorus(mix: 9)           // Warning: mix is a 0..1 amount
```

#### Remediation

Write a value inside the reported range. For a transposition use an interval (`pitch: -12semitones`) or a ratio (`pitch: 0.5` is one octave down). On/off switches such as `oversample` take `0` or `1`.

---

### `UnreadTransformArgument`

- **Category:** Patterns & Harmony
- **Severity:** `error`
- **Summary:** A pattern transform was called with a named or positional argument it does not read, with no argument where one is needed, or with a lower bound above its upper bound.

#### Example Trigger

```tona
riff = [C3 _ Eb3 G3]
a = riff.vel(banana: 3)        // Error: unknown named argument
b = riff.vel()                 // Error: nothing to apply
c = riff.fast(2, 3, 4)         // Error: only the first argument is read
d = riff.transpose(semitones: 7)  // Error: takes its value positionally
e = riff[6..2]                 // Error: lower bound above upper bound
```

#### Remediation

Pass exactly the arguments the transform reads (`SPEC.md` §6): `riff.vel(0.8)`, `riff.vel([1 0.5 0.7 0.5])`, `riff.fast(2)`, `riff + 7semitones`, `riff[2..6]`.

---

### `UnusedModulator`

- **Category:** Parameters & Modulation
- **Severity:** `warning`
- **Summary:** A top-level `Lfo` is declared but no cable or inline expression connects it to a parameter.

#### Example Trigger

```tona
bass = Saw(cutoff: 400hz)
wub  = Lfo(rate: 1/8)          // Warning: no cable, so nothing moves
```

#### Remediation

Connect the modulator with a cable (`wub * 300hz -> bass.cutoff`) or use it inline (`Saw(cutoff: 400hz + wub * 300hz)`). Remove it, or prefix the name with `_`, when it is intentionally idle.

---

### `HostCapabilityUnavailable`

- **Category:** Asset Resolution
- **Severity:** `warning`
- **Summary:** A native plugin is unavailable (error by default; `W011` warning with a frozen stem or `--missing=ignore|replace`), or a track uses a frozen stem, `fallback:`, or skipped external output (`W011`, `SPEC.md` §21.2).

#### Example Trigger

```tona
synth = Vst3("MissingPlugin.vst3")                    // error by default; W011 with frozen stem or --missing=ignore|replace
lead  = Voice(model: #pocket_tts, fallback: #formant) // W011: primary model missing, using explicit fallback
osc   = OscOut(target: "127.0.0.1:9000", path: "/x")  // W011 on browser/sandboxed runtimes without socket I/O
```

#### Remediation

Install the referenced plugin, download/cache the neural model (`tona-render --pull-models` on CLI or browser OPFS in web builds), freeze the track inside a `.tona` v3 bundle (`--freeze`), pass `--missing=ignore` (silent) or `--missing=replace` (best effort), or pass `--strict` to require live resolution only.

---


## Mix Topology & Processing-Budget Lint Codes (`W008`–`W010`, `W012`–`W015`)

Static graph inspection (`AudioAnalyzer::lint_graph` and `AudioAnalyzer::lint_processing_budget`; `W011` is reserved for compiler [`HostCapabilityUnavailable`](#hostcapabilityunavailable) above) flags routing and processing-budget anti-patterns on compiled `CompiledGraph` topologies:

### `W008` (`WARN_UNKEYED_SIDECHAIN`)

- **Severity:** `warning`
- **Summary:** A dynamics node named as a sidechain/ducker receives audio input without a sidechain key trigger.

#### Example Trigger

```tona
kick = Drum(#kick)
bass = Saw(cutoff: 240hz)
bass_duck = Compressor(thresh: -18db, ratio: 4)
bass -> bass_duck -> out
```

#### Remediation

Route the trigger source with `kick.duck(bass, amount: 0.75)` or `kick -> bass_duck.sidechain` instead of leaving the sidechain port unconnected.

---

### `W009` (`WARN_INVERTED_HPF_LADDER`)

- **Severity:** `warning`
- **Summary:** A `LadderFilter` (4-pole low-pass by default) is named like a high-pass filter with `cutoff <= 45 Hz`.

#### Example Trigger

```tona
pad_hpf = LadderFilter(cutoff: 30hz)
pad = Saw()
pad -> pad_hpf -> out
```

#### Remediation

Use `.hpf(30hz)` or `HighPass(cutoff: 30hz)` to remove sub-rumble without low-passing audible content.

---

### `W010` (`WARN_DANGLING_EFFECT_NODE`)

- **Severity:** `warning`
- **Summary:** An effect node receives incoming audio but has no outgoing audio connection to a bus or master.

#### Example Trigger

```tona
lead = Saw()
hall = Reverb(mix: 0.35)
lead -> hall
```

#### Remediation

Chain the effect inline (`lead = Saw().reverb(0.35)`) or route its output into a bus or `out`.

---

### `W012` (`WARN_SERIAL_BRICKWALL_LIMITERS`)

- **Severity:** `warning`
- **Summary:** A directed audio path traverses two or more explicit brickwall limiters (`Limiter` or `TruePeakMaximizer`) in series.

#### Example Trigger

```tona
drums = Bus(Drum(#kick), Drum(#snare)).limit(ceiling: -1db)
master_lim = Limiter(ceiling: -1db)
drums -> master_lim -> out
```

#### Remediation

Remove inline track/bus brickwall `.limit(...)` stages and leave peak ceiling protection to a single final limiter or `MasterBus(preset: #transparent)`.

---

### `W013` (`WARN_STACKED_ENCLOSURE_NOTCHES`)

- **Severity:** `warning`
- **Summary:** Three or more `2.5–3.3 kHz` peaking/notch cuts (`gain <= -2.0 dB`) appear across the graph, or two or more stack in series on one signal path.

#### Example Trigger

```tona
lead = Saw().eq(peak2_freq: 2.9khz, peak2_gain: -4db)
bus = Bus(lead).eq(peak2_freq: 3.1khz, peak2_gain: -3.5db)
```

#### Remediation

Do not carve stacked `2.5–3.3 kHz` enclosure notches to chase small-speaker crest advisories; shape source filter cutoff/envelope or apply at most one gentle tonal adjustment.

---

### `W014` (`WARN_EXCESSIVE_BUS_STEREO_WIDTH`)

- **Severity:** `warning`
- **Summary:** A `StereoImager` with `width > 1.65` sits on a multi-source bus (`Bus`/`Mixer`) or terminal master path.

#### Example Trigger

```tona
synths = Bus(Saw(), Pulse()).width(1.85)
```

#### Remediation

Keep bus/master `StereoImager` width `<= 1.65` and build width at the source with stereo unison (`PolySynth` `unison`/`spread`) or `Chorus(#ensemble | #dimension)`.

---

### `W015` (`WARN_DOUBLE_MASTERING_INTO_MASTER_BUS`)

- **Severity:** `warning`
- **Summary:** An upstream mastering dynamics + ceiling stack (`Compressor`/`MultibandComp` paired with `Limiter`/`TruePeakMaximizer`/`SoftClipper`) feeds into a `MasterBus` whose internal compressor or loudness normalizer is active.

#### Example Trigger

```tona
mix_bus = Bus(Drum(#kick), Saw()).compress(thresh: -14db, ratio: 3).limit(ceiling: -1db)
```

#### Remediation

Switch `master = MasterBus(preset: #transparent)` (or `mastering: #raw`) or remove the redundant upstream bus limiter/compressor stack.

---

## Diagnostic Severity Levels

Tona diagnostics use standard severity classifications:

| Severity | Identifier | Compiler Behavior |
|:---|:---|:---|
| **Error** | `error` / `SEVERITY_ERROR` | Compilation fails; in live mode playback keeps the last valid graph (`SPEC.md` §20.1). |
| **Warning** | `warning` / `SEVERITY_WARNING` | Compilation succeeds; non-fatal semantic or mix/harmony issue reported. |
| **Info** | `info` / `SEVERITY_INFO` | Diagnostic note or suggestion for editor tooling and the studio UI. |
