# THE PROMETHEUS LATTICE: 55-Minute Multi-Genre Song Epos & Long-Form Multi-BPM Engine Architecture

## 1. Executive Summary & Artistic Vision

**The Prometheus Lattice (_From Bronze to Silicon and Back_)** is a continuous **55-minute (`3,300.0`-second, `1,513` local-bar / `6,600` master-beat)** symphonic, acoustic, and electronic odyssey engineered in **Tona (`crates/tonalang` + `crates/tonband`)**.

A 55-minute composition that traverses 11 genres and tempos (`54 BPM` $\to$ `108 BPM` $\to$ `96 BPM` $\to$ `86 BPM` $\to$ `124 BPM` $\to$ `126 BPM` $\to$ `138 BPM` $\to$ `116 BPM` $\to$ `174 BPM` $\to$ `128 BPM` $\to$ `54 BPM`) faces two opposite artistic failure modes:

1. **Boredom / Monotony**: Repeating static 4-bar loops or uniform synth patches until the ear fatigues.
2. **Incoherence / "Jukebox Confusion"**: Jumping abruptly between unrelated genre exercises with no shared thematic memory.

To solve both simultaneously, **The Prometheus Lattice** is governed by four architectural pillars:

1. **Three Invariant Leitmotifs ($\alpha, \beta, \gamma$)**: 85% of all melodies, basslines, chord progressions, and rhythmic ostinatos across all 11 movements are strict mathematical transformations (inversion, retrograde, modal re-coloring, augmentation/diminution, acid portamento, or polyrhythmic phase-shifting) of three core cells.
2. **Exact Metric Modulation & Acoustic-to-Electronic Morphing Bridges**: Every BPM transition uses either a mathematical subdivision identity (e.g., `54 BPM` 16th-note $\equiv$ `108 BPM` 8th-note; `116 BPM` 8th-triplet $\equiv$ `174 BPM` 8th-note at `172.41 ms`), a polyrhythmic cross-fade, or a slewed tape/vinyl motor curve (`bpm A -> B over N.bars`).
3. **Studio Synthesis Law**: Naive chiptune clichés (raw `#pulse`/`#triangle` chords, 16th-note octave-jumping platformer basslines, dry un-articulated horn/guitar tables, quantized block-aligned 4-bar loops) are prohibited across Movements I–VI and VIII–XI. Every acoustic and electronic voice uses physical modeling (`ModalSynth`, `Waveguide`, `Formant`), multi-band split bass (`Layer(...)` with clean mono sine sub `< 110 Hz` + saturated `140–350 Hz` upper harmonics), micro-timing pocket (`.nudge(±ms)`, swing), and asynchronous phrase lengths. The _only_ appearance of an 8-bit aesthetic is a deliberate 60-second cold-boot episode in Movement VII (`32:23.8–33:23.8`, `0xEDGE0`) before it is swallowed by a resonant acid bass line.
4. **Original Secondary Themes and Two Public-Domain Quotations**: Besides the three leitmotifs, each movement has its own original secondary themes (`theme_*` in `lib/leitmotifs.tona`), written to answer or extend Leitmotifs $\alpha, \beta, \gamma$. The suite quotes exactly two existing works, both in the public domain and labelled as such in the source: the opening figure of J.S. Bach's _Toccata in D minor_ (BWV 565) in Movement VI and the long–short–short rhythm of the Allegretto from Beethoven's _Symphony No. 7_ in Movement X.

---

## 2. The Three Unifying Leitmotifs (Compositional DNA)

### 2.1 Leitmotif $\alpha$ — _"The Prometheus Cell"_ (`[0, +3, +5, +6, +7]` Semitones)

In `D`: **`D4 – F4 – G4 – G#4 – A4`** (`1 – b3 – 4 – #4/b5 – 5`).

- **Musicological Design**:
  - The interval sequence `+3, +2, +1, +1` bridges the minor pentatonic frame (`D - F - G - A`) with the chromatic passing tone `G# / Ab`.
  - In **Lydian (`D Lydian`, Mvts I & XI)**, `F` ascends to `F#`, turning `G#` into the luminous **Lydian `#4`** (`D - F# - G# - A`).
  - In **Dorian / Cumbia / Jazz-Hop / Swing (`Mvts II, III, IV, V`)**, `G# / Ab` is the expressive **blues `b5`** chromatic passing tone between the 4th and 5th scale degrees.
  - In **Baroque Complextro (`Mvt VI`)**, when harmonized over `A` harmonic minor or `D` harmonic minor, `G#` functions as the **leading tone** of a diminished seventh chord (`G#dim7 -> Am`).
  - In **Phrygian acid techno (`Mvt VII`)**, when inverted from `A` down to `D` (`A - F# - E - Eb - D`), `Eb` becomes the dark **Phrygian `b2`** upper neighbor to `D`.

```ruby
// Canonical Leitmotif Alpha definitions (lib/leitmotifs.tona)
let motif_alpha_prime     = [D4 _ F4 G4 G#4 A4 _ _]
let motif_alpha_lydian    = [D4 _ F#4 G#4 A4 _ E4 _]
let motif_alpha_retro     = [A4 _ G#4 G4 F4 _ D4 _]
let motif_alpha_inverted  = [D5 _ B4 A4 G#4 G4 _ _]
let motif_alpha_acid_line = [D2! F2 G3->G#3 A2! _ D3->D2 F2 G#2!]
```

### 2.2 Leitmotif $\beta$ — _"The Lament Tetrachord"_ (`1 – b7 – 6 – b6 – 5`)

In `D`: **`D – C – B – Bb – A`** (the synthesis of the Dorian descending bass `D - C - B - A` and the Baroque _passacaglia_ lament bass `D - C - Bb - A`).

- **Harmonic Reinterpretations**:
  - **Act I (Sequencer space music)**: `Dm9 -> C6/9 -> Bm7b5 -> Bbmaj7#11 -> Asus4 -> A7b9` (8 bars per chord cycle).
  - **Act II (Cumbia & Jazz-Hop)**:
    - _Cumbia Tumbao_: Syncopated `1 - _ - 5 - b7` baby-bass walking `A1 -> G1 -> F#1 -> F1 -> E1`.
    - _Jazz-Hop_: Smooth voice-led `Fm9 -> Ebmaj9 -> Dm7b5 -> Dbmaj9 -> C7alt` (`[Fm9, Ebmaj9, Dm7b5, Dbmaj9].voice_lead()`).
  - **Act III (Electro-Swing & Complextro)**:
    - _Electro-Swing_: Quarter-note walking upright bass `D2 - C2 - B1 - Bb1 - A1 -Bb1 - B1 - C2`.
    - _Filter house / Complextro_: Planing parallel seventh chords `Dm9 -> Cmaj9 -> Bbmaj9 -> A7#9` pumped by dual-tier sidechain compression.
  - **Act IV (Drum & Bass)**: Continuous pitch-gliding detuned saw bass `[C1->Bb0 _ A0->Ab0 _ G0]`.
  - **Act V (Progressive house & Grand Tutti)**: 64-bar additive filter progression over `Fm11 -> Dbmaj9 -> Abmaj7 -> Eb6` modulating to `Dm9 -> Bbmaj9 -> C6/9 -> A7`.

### 2.3 Leitmotif $\gamma$ — _"The 3-3-3-3-4 Tresillo-Clave Lattice"_

A 16-step additive / Euclidean rhythmic skeleton: **`[3 + 3 + 3 + 3 + 4] = 16` sixteenth notes** (`[x . . x . . x . . x . . x . x .]`).

- Embeds both the traditional _tresillo_ (`3 + 3 + 2`) in each half-bar and a `3:4` metric-modulation ratio against the quarter-note pulse (`4 + 4 + 4 + 4`), acting as the rhythmic lock across tempo transitions.

---

## 3. Complete 55-Minute Timeline & Movement Specifications

Base reference clock: `bpm: 120.0` (`2.0` master beats = `1.0` wall-clock second). Every movement is defined with an exact integer count of `local_bars` at its local `bpm:` so all internal 4-, 8-, and 16-bar phrases resolve on exact barlines:

|   Act   |   Mvt    | Title                                    |        BPM        | `local_bars` | Exact Seconds |                Cumulative Time                 |       Master Beats (`@120`)        | Key / Mode                       | Genre & Instrumentation                                  | Secondary Themes                                                 |
| :-----: | :------: | :--------------------------------------- | :---------------: | :----------: | :-----------: | :--------------------------------------------: | :--------------------------------: | :------------------------------- | :------------------------------------------------------- | :--------------------------------------------------------------- |
|  **I**  |  **I**   | _Tintinnabuli & Tears_                   | `54` (`108` half) |     `60`     |   `266.67s`   |               `0:00.0 – 4:26.7`                |              `533.33`              | `D Lydian` $\to$ `Dorian`        | Ambient bell triads, felted piano, analog brass          | `theme_bell_triad`, `theme_rain_brass`                           |
|  **I**  |  **II**  | _Prism Sequencer_                        |       `108`       |    `132`     |   `293.33s`   |               `4:26.7 – 9:20.0`                |              `586.67`              | `D Dorian` $\to$ `G Min`         | Analog step sequencers, singing lead, string machine     | `theme_sonar_ping`, `theme_slow_lament`                          |
| **II**  | **III**  | _Selva de Bronce (Cumbia & Chicha)_      |       `96`        |    `120`     |   `300.00s`   |               `9:20.0 – 14:20.0`               |              `600.00`              | `A Dorian` / `Phryg Dom`         | Cumbia percussion, marimba, nylon pluck, tonewheel organ | `theme_organ_montuno`, `theme_sax_quiebre`                       |
| **II**  |  **IV**  | _Rain on the Tines (Jazz-Hop)_           |       `90`        |    `136`     |   `362.67s`   |              `14:20.0 – 20:22.7`               |              `725.33`              | `F Dorian` $\to$ `Ab Lyd`        | Swung drums, tine electric piano, celesta, saxophone     | `theme_celesta_refrain`, `theme_flute_drift`                     |
| **III** |  **V**   | _Speakeasy Hyperdrive (Electro-Swing)_   |       `124`       |    `156`     |   `301.94s`   |              `20:22.7 – 25:24.6`               |              `603.87`              | `D Dorian` / `Phryg Dom`         | Rhythm guitar, walking bass, brass section, house drums  | `theme_brass_serpent`, `theme_tom_call`                          |
| **III** |  **VI**  | _Cross & Toccata (Electro / Complextro)_ |       `126`       |    `220`     |   `419.05s`   |              `25:24.6 – 32:23.7`               |              `838.10`              | `F# Min` $\to$ `D Min`           | Synth-funk bass, pipe organ, four hocketed basses        | `theme_chase_arp`; Bach _Toccata in D minor_ (public domain)     |
| **IV**  | **VII**  | _0xEDGE0 Furnace_                        |       `138`       |    `120`     |   `208.70s`   |              `32:23.7 – 35:52.4`               |              `417.39`              | `F# Phrygian` $\to$ `D Phryg`    | Pulse-wave cold boot, rumble kick, resonant acid bass    | `motif_alpha_cold_boot`, `motif_alpha_acid_line`                 |
| **IV**  | **VIII** | _Fractured Lattice (Polymetric IDM)_     | `116` $\to$ `120` |    `116`     |   `240.00s`   |              `35:52.4 – 39:52.4`               |              `480.00`              | `D Min` (Coprime)                | Mallet resonators, coprime step lengths, felted piano    | `theme_chamber_piano`                                            |
| **IV**  |  **IX**  | _Timeless Pendulum (Drum & Bass)_        | `174` $\to$ `180` |    `198`     |   `270.47s`   |              `39:52.4 – 44:22.8`               |              `540.94`              | `C Min` $\to$ `F Min`            | 16-slice breakbeat, detuned saw bass, liquid pads        | `theme_flute_drift`, `theme_celesta_refrain` reprises            |
|  **V**  |  **X**   | _Grand Synthesis_                        |       `128`       |    `208`     |   `390.00s`   |              `44:22.8 – 50:52.8`               |              `780.00`              | `F Min` $\to$ `Ab Maj` $\to$ `D` | Progressive plucks, orchestra, full-ensemble tutti       | `theme_horizon_arp`; Beethoven Allegretto rhythm (public domain) |
|  **V**  |  **XI**  | _Stille im Silizium (The Eternal Bell)_  | `54` (`108` half) |     `55`     |   `244.44s`   | `50:52.8 – 54:57.3` (+`2.7s` tail = `55:00.0`) | `488.89` (+`5.49` tail = `6600.0`) | `D Lydian`                       | Shimmer pads, felted piano, bourdon bell                 | Cyclical return to Mvt I `bell_bourdon` (`0:00`)                 |

---

## 4. Movement Designs

### 4.1 Movement I: _Tintinnabuli & Tears_ (`0:00.0 – 4:26.7`, `54 BPM` / `108 BPM` Halftime, `60 Bars`)

- **Technique**:
  - **Two-voice bell-triad writing**: a felted `Waveguide` piano plays slow diatonic scale degrees while a high crystalline bell/harp voice sounds only pitches of the tonic triad and its fifth (`theme_bell_triad`).
  - **Analog brass swells**: dual detuned `Saw` brass with velocity-coupled filter envelope (`cutoff: 320.hz -> 3600.hz`) and pitch glides (`G#4->A4`, the top of Leitmotif $\alpha$) in `ShimmerReverb` (`decay: 0.92`).
- **Transition T1 (`4:26.7`)**: In the final 8 bars of Movement I, a muted 16th-note step-sequencer figure (`138.9 ms` per step at 54 BPM) fades in on `D2 - D3 - A2 - D3`. At `4:26.7`, `108 BPM` locks in ($54 \times 2 = 108$), reinterpreting that exact `138.9 ms` subdivision as an 8th-note pulse.

### 4.2 Movement II: _Prism Sequencer_ (`4:26.7 – 9:20.0`, `108 BPM`, `132 Bars`)

- **Technique**:
  - **Dual analog step sequencers**: 16-step sequence in `D Dorian` with `.ratchet(3)` bursts on steps 7 and 15, sweeping a 4-pole ladder filter from `280 Hz` to `4.2 kHz` over 64 bars.
  - **Sonar ping and singing lead**: opens with a high resonator ping (`theme_sonar_ping`) through `PingPongDelay(time: 416.ms, feedback: 0.65)`. Over a warm tonewheel organ pad, a singing lead plays the slow `theme_slow_lament` and immediately answers with **Leitmotif $\alpha$** (`D4 - F4 - G4 - G#4 - A4`).

### 4.3 Movement III: _Selva de Bronce (Cumbia & Chicha)_ (`9:20.0 – 14:20.0`, `96 BPM`, `120 Bars`)

- **Technique**:
  - **Traditional cumbia percussion**: no four-on-the-floor kick. The groove is driven by the cumbia percussion triangle:
    - `llamador`: Strict upbeat call (`[_ x _ x _ x _ x]`).
    - `guacharaca` & `maracon`: 16th-note velocity whip (`[0.22, 0.15, 0.85, 0.48]`).
    - `contrabajo`: Acoustic baby-bass `1 - _ - 5 - b7` _tumbao_ walking **Leitmotif $\beta$** (`A1 -> G1 -> F#1 -> F1 -> E1`).
  - **Chicha guitar**: spring-reverb electric guitar trading **Leitmotif $\alpha$** with an accordion-like reed voice.
  - **Secondary themes**: at bar 48 an organ montuno (`theme_organ_montuno`) resolves into Motif $\alpha$; the _quiebre_ section gives the saxophone its own unison line (`theme_sax_quiebre`).

### 4.4 Movement IV: _Rain on the Tines (Jazz-Hop)_ (`14:20.0 – 20:22.7`, `90 BPM`, `136 Bars`)

- **Technique**:
  - **Celesta refrain**: a fragile celesta ostinato (`theme_celesta_refrain`) repeats patiently every 2 bars and is answered by a transposed statement of **Leitmotif $\alpha$** on harp.
  - **Swung pocket**: dusty drums enter at `90 BPM` with late hi-hats (`.nudge(+16.ms)`), rimshots on `2` and `4`, and a warm electric bass nudged behind the kick. A tine electric piano plays voice-led jazz ninths with muted brass swells answering a breathy saxophone improvising on **Leitmotif $\alpha_R$ (Retrograde)**; the flute adds `theme_flute_drift`.

### 4.5 Movement V: _Speakeasy Hyperdrive (Electro-Swing)_ (`20:22.7 – 25:24.6`, `124 BPM`, `156 Bars`)

- **Technique**:
  - **Swing band over house drums**: acoustic "la pompe" rhythm guitar (accented beats 2 & 4) and a walking upright bass (walking **Leitmotif $\alpha$** `D2 - F2 - G2 - G#2 - A2`) with a tight 124 BPM house kick and sidechained 4-part drop-2 brass.
  - **Secondary themes**: a floor-tom call (`theme_tom_call`) and a brass/saxophone line that follows the swing progression (`theme_brass_serpent`) before trading 2-bar phrases with a sawtooth electro bass.

### 4.6 Movement VI: _Cross & Toccata (Synth-Funk & Baroque Complextro)_ (`25:24.6 – 32:23.7`, `126 BPM`, `220 Bars`)

- **Technique**:
  - **Synth-funk into octave arpeggio**: opens with a syncopated mono-synth bass and slap-bass interlock with horn stabs that morph into a 16th-note octave-and-fifth bass arpeggio (`theme_chase_arp`) sweeping from `200 Hz` to `10 kHz`.
  - **Baroque statement and four-bass drop**: dual-bus sidechain architecture (`pad_sc` at `-10 dB` pump, `lead_sc` at `-2.5 dB` pocket). At bar 96, drums cut for a pipe organ statement of the opening mordent of **J.S. Bach's _Toccata in D minor_ (BWV 565, public domain)** (`A5 - G5 - A5`), which inverts into **Leitmotif $\alpha_I$** and drops after a 1-beat gap into a 4-bass complextro call-and-response.

### 4.7 Movement VII: _0xEDGE0 Furnace_ (`32:23.7 – 35:52.4`, `138 BPM`, `120 Bars`)

- **The cold boot (`Bars 1–32`, `32:23.7 – 33:19.3`)**:
  - Following a buffer-underrun crash at the end of Movement VI, bare silicon boots up (`0xEDGE0`). For 32 bars a `#pulse` lead and FM slap bass play **Leitmotif $\alpha$** (`motif_alpha_cold_boot`) through a `Bitcrusher { bits: 6, downsample: 4 }`.
- **The acid takeover (`Bars 33–120`, `33:19.3 – 35:52.4`)**:
  - At bar 33 a **rumble kick** enters (an analog-style kick whose parallel send passes through `Reverb -> Distortion -> LowPass(105.hz) -> SidechainCompressor` to create a rolling sub-bass on every offbeat).
  - Simultaneously a resonant **diode-ladder acid bass (`filter_type: #diode`)** turns the 8-bit melody into **Leitmotif $\alpha$ acid line** (`[D2! F2 G3->G#3 A2! _ D3->D2]`) with resonant squelch (`resonance: 0.86, env_mod: 0.85`) and overdrive.

### 4.8 Movement VIII: _Fractured Lattice (Algorithmic IDM & Physical Resonators)_ (`35:52.4 – 39:52.4`, `116 -> 120 BPM`, `116 Bars`)

- **Technique**:
  - **Resonator lattice**: `ModalSynth` physical resonators (`#metal`, `#wood`, `#membrane`) and `FrequencyShifter` (+1.8 Hz inharmonic bell shift) sequenced in **coprime polymetric step lengths** (`5`, `7`, `11`, and `16` steps) with per-step parameter locks (`decay:`, `brightness:`, `pan:`).
  - **Chamber piano**: at bar 56 the metallic percussion parts to reveal an intimate, close-miked felted piano playing `theme_chamber_piano` and **Leitmotif $\alpha$** over major-7th/minor-9th harmony while soft granular shimmer falls around it.
- **Transition T8 (`39:52.4`, Exact $3:2$ Metric Modulation)**: In the final 16 bars of Movement VIII (`116 -> 120 BPM`), metallic hi-hats introduce 8th-note triplets (`3` per beat). At `39:52.4`, the tempo locks to **`174 BPM`** (and accelerates to **`180 BPM`** in the climax, where `180 BPM` is the exact $3:2$ metric modulation of `120 BPM` and the exact $2:1$ double-time of Movement IV's `90 BPM`), launching the sliced breakbeat with zero speed discontinuity.

### 4.9 Movement IX: _Timeless Pendulum (174 $\to$ 180 BPM Drum & Bass)_ (`39:52.4 – 44:22.8`, `174 -> 180 BPM`, `198 Bars`)

- **Technique**:
  - **Sliced breakbeat**: 16-slice chopped drum break (`Sample("drum_break_120bpm.wav").slice(16)`) with pitched snare rolls (`12^+4`), reversed ghost hits (`6.rev`), and a soaring half-speed (`87 -> 90 BPM` feel) `Formant` choir pad + analog brass singing **Leitmotif $\alpha$**.
  - **Detuned saw bass**: dual-layer `Layer(...)` bass—a pure mono `Sine` sub (`< 110 Hz`) locked to a detuned `Saw` + `Wavefolder` + dual notch `AutoFilter` mid-bass (`110 Hz – 5 kHz`) gliding chromatically down **Leitmotif $\beta$** (`C1->Bb0->A0->Ab0->G0`) with `SpectralDemask` carving space for the kick and snare.
  - **The 180 / 90 BPM Dual-Speed Climax (`Bars 132–198`)**: In the final 66 bars, the drums hit `180 BPM` while the jazz-hop tine piano (`90 BPM` halftime feel from Movement IV) and brass stabs interlock at exact `2:1` metric ratio.

### 4.10 Movement X: _Grand Synthesis_ (`44:22.8 – 50:52.8`, `128 BPM`, `208 Bars`)

- **Technique**:
  - **Progressive build**: emerges from the `90 BPM` halftime sub-bass tail with a patient 16th-note pluck/piano arpeggio (`theme_horizon_arp`) that accelerates (`bpm 90 -> 128 over 16.bars`) and slowly opens its filter from `220 Hz` to `9.5 kHz` over 64 bars, underpinned by the `LONG - short - short | LONG - LONG` rhythmic ostinato of the Allegretto from **Beethoven's _Symphony No. 7_ (public domain)**.
  - **The Grand Counterpoint Tutti (`Bars 112–208`, `47:52.8 – 50:52.8`)**: Unites the signature voices of all 5 Acts in 4-part symphonic counterpoint:
    1. **Harmonic Bed**: 16-voice supersaw + Baroque pipe organ (`Dm9 -> Bbmaj9 -> C6/9 -> A7`).
    2. **Rhythmic Engine**: 128 BPM house kick & snare + cumbia `guacharaca`/`llamador` offbeats + high-passed ghost breakbeat.
    3. **Primary Melodic Voice**: Brass section + chicha guitar playing **Leitmotif $\alpha$ (Prime)**.
    4. **Counter-Subject**: Acid bass line + analog brass playing **Leitmotif $\alpha_I$ (Inversion)**.

### 4.11 Movement XI: _Stille im Silizium (Apotheosis & The Eternal Bell)_ (`50:52.8 – 55:00.0`, `54 BPM`, `55 Bars` + `2.7s` Tail)

- **Technique**:
  - At `50:52.8`, all drums and bass cut on the downbeat, leaving a 20-second cathedral `ShimmerReverb` halo. The key resolves into luminous **`D Lydian`**, where the `#4` (`G#`) that drove 50 minutes of blues, acid, and tritone tension finally rests as the serene Lydian fourth.
  - The felted bell-triad piano, analog brass, and saxophone play one final, quiet statement of **Leitmotif $\alpha\_{\text{Lyd}}$**.
  - At `54:35`, the `bell_bourdon` (`ModalSynth`) strikes `D1` (`36.7 Hz`), decaying naturally to `-70 dBFS` at `55:00.0` so the end of Movement XI loops seamlessly back into `0:00.0` of Movement I.

---

## 5. Compiler & Runtime Architecture Upgrades (`crates/tonalang`)

### 5.1 Per-Section `local_bars:` & `duration_secs:` Exact Bar-Boundary Scaling (`sections_and_instantiation.rs`)

- **Problem**:
  - In `Evaluator::eval_section_def` (`crates/tonalang/src/evaluator/expressions/sections_and_instantiation.rs:156-339`), `actual_dur` was previously evaluated in master-clock beats _before_ `self.current_time_scale` was updated by the section's `bpm:` or `speed:` argument, and `.step([...])` / `.chords([...])` did not divide default step durations by `self.current_time_scale`.
- **Solution**:
  - Compute the section's `next_time_scale` and `next_beats_per_bar` (`meter:`) **before** resolving `section_dur`.
  - Support `local_bars:` (scaling `n_bars * next_beats_per_bar / next_time_scale`) and `duration_secs:` / `secs:` (scaling `secs * (self.bpm / 60.0)`) in `eval_section_def`.
  - Scale `.step()`, `.play()`, `.chords()`, and `.roll()` by `1.0 / self.current_time_scale` so drum step grids, melodies, arpeggios, and chord progressions remain 100% beat-locked across all section tempos (`54 BPM`, `90 BPM` .. `180 BPM`).

### 5.2 Runtime `"master"."bpm"` Automation Curve Integration (`runtime/events.rs` & `runtime/mod.rs`)

- **Solution**:
  - In `AudioRuntime::evaluate_automation_curves`, when `curve.target_node == "master" && curve.param == "bpm"` and `current_val > 0.0`, update `self.bpm = current_val` directly so continuous `bpm A -> B over N.bars` curves smoothly accelerate/decelerate the master transport clock during genre-morph bridges.

### 5.3 Multi-File Module & Import/Export System (`evaluator/modules.rs`, `parser/declarations.rs`)

- **Solution**:
  - Full support for `import "path.tona"`, `use "path.tona"`, `import "path.tona" as alias`, `import { a, b as c } from "path.tona"`, `from "path.tona" import ...`, and `export const` / `pub const`.
  - Diamond-import caching (`loaded_file_modules`) ensures shared studio libraries (`lib/leitmotifs.tona`, `lib/mix_console.tona`) are evaluated once and shared across all 11 movement modules without duplicating DSP nodes, while aliased movement imports (`import "movements/01_...tona" as mvt01`) namespace movement-local sections (`mvt01.dawn`) and isolate movement-local synths.

---

## 6. Fluent Genre-Morphing Architecture: The 3-Layer _Anchor–Pivot–Seed_ Protocol

To ensure the 55-minute epos **evolves fluently and plays with genres** rather than sounding like 11 separate tracks stitched together, every transition between movements (`T1` through `T10`) is constructed as a **16-bar 3-Layer Overlapping Morph (`#morph_to_...`)**:

```mermaid
flowchart LR
    subgraph GenreA["Genre A (Final 8 Bars)"]
        A1["Anchor Voice (Sustains & Morphs Timbre)"]
        A2["Rhythmic Pivot (Shifts to 3-3-3-3-4 Clave)"]
        A3["Genre B Seed (Enters High-Passed / Muted)"]
    end
    subgraph MorphBridge["Overlap Window (overlap: 8.bars, bpm A -> B)"]
        M1["Anchor Filter/Waveguide Cross-Modulation"]
        M2["Subdivision Identity Lock (2:1, 3:2, or Tempo Glide)"]
        M3["Seed Bass & Percussion Open Full-Spectrum"]
    end
    subgraph GenreB["Genre B (Arrival Bar 1)"]
        B1["Anchor Resolves as Counter-Melody in Genre B"]
        B2["New Genre Groove Drops on Beat 1"]
    end
    GenreA --> MorphBridge --> GenreB
```

1. **Layer 1 — The Timbral Anchor (Continuity)**:
   - Never cut all instruments at a movement boundary. At least **two instruments from Movement $N$ continue playing into the first 16 bars of Movement $N+1$**, re-contextualized inside the new genre:
     - _Mvt I $\to$ II_: The analog brass and bell-triad piano continue singing over the newly arrived 108 BPM step sequence and sonar ping.
     - _Mvt II $\to$ III_: The 16-step synth sequence shifts to the `3-3-3-3-4` clave pattern while its filter closes down into a woody plucked _tumbao_, interlocking directly with the entering cumbia `guacharaca` and `llamador`.
     - _Mvt III $\to$ IV_: The chicha guitar (`SpringReverb`) and `maracon` shaker slow from `96` to `90 BPM`, trading phrases with the entering celesta refrain and tine-piano ninth chords.
     - _Mvt IV $\to$ V_: The tine piano and saxophone from the `90 BPM` jazz-hop lounge accelerate alongside a walking upright bass into the `124 BPM` speakeasy before the electro-swing kick and brass section drop.
     - _Mvt V $\to$ VI_: The brass section locks into a syncopated disco-funk stab pattern (`124 -> 126 BPM`) as a 16th-note bass arpeggio and mono-synth funk bass rise underneath.
     - _Mvt VI $\to$ VII_: The Baroque pipe organ and complextro bass accelerate (`126 -> 138 BPM`) into a bitcrushed digital buffer-freeze (`0xEDGE0`), which after 60 seconds of pulse-wave cold boot is taken over from below by the acid bass and rumble kick.
     - _Mvt VII $\to$ VIII_: The acid line fractures into coprime `5/16` and `7/16` metallic `ModalSynth` percussion steps (`138 -> 116 BPM`), gradually clearing to reveal the intimate felted piano.
     - _Mvt VIII $\to$ IX_: Over the felted piano and 8th-note triplet metallic bells (`116 -> 120 BPM`), the 16-slice breakbeat fades in through a rising BandPass filter, snapping at exact `3:2` metric modulation into `174 -> 180 BPM` drum & bass while the piano & choir continue at `87 -> 90 BPM` halftime.
     - _Mvt IX $\to$ X_: The `180 BPM` breakbeat strips down to its `90 BPM` halftime sub-bass and celesta/pluck arpeggio, which smoothly glides to `128 BPM` for the 64-bar progressive buildup and the Grand Counterpoint Tutti.
     - _Mvt X $\to$ XI_: On the final peak chord of the Grand Tutti (`50:52.8`), all drums and bass vanish into a 20-second cathedral shimmer tail, leaving the `D Lydian` bell-triad piano, analog brass, and `bell_bourdon` to close the circle at `54 BPM`.

2. **Layer 2 — Dual-Genre Hybridization Play**:
   - Inside the body of every movement, genres actively play with one another:
     - _Baroque Complextro (Mvt VI)_ pits a Baroque pipe organ against wavefolded bass growls and synth-funk horn stabs.
     - _Speakeasy Hyperdrive (Mvt V)_ pits swing-era clarinet & acoustic rhythm guitar against sawtooth electro bass and sidechained house drums.
     - _Timeless Pendulum (Mvt IX)_ pits 180 BPM chopped breakbeats and detuned saw bass against 90 BPM jazz-hop tine-piano chords and cathedral choir.

---

## 7. Production Laws

Every movement in `examples/prometheus_lattice/` follows three production laws:

1. **Law 1 — The 3-Way Conversational Rule (Lead Call $\leftrightarrow$ Horn Punctuation $\leftrightarrow$ Rhythm Pocket Fill)**:
   - No instrument ever plays a static, un-answered loop. Every 2-bar or 4-bar cell is a three-way conversation:
     - **Call (Beats 1–3)**: Primary melodic voice states a phrase of **Leitmotif $\alpha$**.
     - **Horn / Synth-Brass Punctuation (Beat 4 `&` / Bar 2 Beat 1 `&`)**: The 4-voice horn section (`horn_section`) answers with crisp, short-gate (`gate: 0.35`) drop-2 ninth/thirteenth stabs in the rhythmic gaps.
     - **Rhythm Section Turnaround (`last(1.bar)` / `pickup(2.beats)`)**: Bass (`funk_bass` / `upright_bass`), keys (`funk_clav` / `tine_piano`), and guitar (`chicha_guitar`) execute a tight syncopated fill leading into the next downbeat.
2. **Law 2 — 3-Plane Depth Staging**:
   - **Plane 1 (Dry Up-Front Punch)**: Kick, Snare, Sub Bass, and Funk/Slap Bass hit with immediate transient clarity (`Transient Grid >= 60%`) through `SpectralDemask` so the kick and bass never mask each other (`70–95 Hz`).
   - **Plane 2 (Wood-Room Early Reflections, `18–32 ms`)**: Tine piano, Piano, Horns, Guitar, and Cumbia Percussion sit in a warm, wide early-reflection studio stage (`Stereo Width 0.35–0.68`, `Phase Correlation >= +0.40`).
   - **Plane 3 (Cathedral Shimmer Horizon, High-Passed at `260 Hz`)**: Analog Brass, Symphonic Strings, and Choir float behind the drums without ever clouding the `180–400 Hz` lower midrange.
3. **Law 3 — Measure-First Multi-Device Mastering (`100/100` Across Studio, Club, Laptop, Phone, Earbuds)**:
   - Calibrated shared master console (`examples/prometheus_lattice/lib/mix_console.tona`) with:
     - `MonoMaker { crossover: 120.hz, mono_amount: 1.0 }` for rock-solid mono-compatible sub-bass.
     - Split Sub (`50–105 Hz`) + Saturated Upper-Harmonic Bass (`140–320 Hz`) so Laptop (`180 Hz` HPF) and Phone (`350 Hz` HPF) speakers perceive the full bassline (`Missing Fundamental Ratio >= 0.45`).
     - Dedicated `mid_high_limit` transient controller keeping small-speaker Crest Factor `<= 16.5 dB` while preserving natural studio dynamics (`Crest Factor 9.5–15.0 dB` on full-range studio monitors).
     - Low-passed high-hat/shaker bus (`7.5 kHz`) eliminating raw white-noise derivative spikes (`0.00 discontinuities/sec`).

---

## 8. Sound Design, Velocity Articulation, Intimate Breakdown Sanctuaries & 54-Section Continuous Filter Handoffs

To ensure the 55-minute epos feels like a living performance rather than a mechanical sequencer loop, every movement implements four sound design pillars:

### 8.1 Expressive Velocity Contours (`[Note, vel]`, `vels:`, `gates:`, `humanize:`, `swing:`)

- **Melodic & Harmonic Phrasing (`examples/prometheus_lattice/lib/leitmotifs.tona`)**:
  - Every statement of **Leitmotif $\alpha$**, **Leitmotif $\beta$**, **Leitmotif $\gamma$**, the horn stabs (`horn_answer_*`), and all secondary themes (`theme_*`) uses explicit per-note velocities (`0.62` to `0.98`) so phrases breathe naturally with crescendo/decrescendo arcs.
  - Shared 16-step and 4-bar articulation curves (`vels_pocket_16`, `vels_sequencer_16`, `vels_cumbia_tumbao_16`, `vels_lazy_swing_16`, `vels_crescendo_16`, `vels_decrescendo_16`, `vels_arch_phrase_16`, `vels_chord_breathe_4`, `gates_funk_tight_16`, `gates_legato_singing_16`, `gates_staccato_plucks_16`) are applied across melody and chord parts in all 11 movements.
- **Drum & Percussion Micro-Dynamics**:
  - Every step pattern combines accented downbeats/backbeats (`X`, velocity `1.0`), standard hits (`x`, velocity `0.78`), and ghost notes (`o`, velocity `0.38`), paired with subtle per-instrument micro-timing (`humanize: 0.008..0.022`) and groove pocket (`swing: 0.54..0.62` in Movements III, IV, and V).

### 8.2 Zero-Click FX Chains (`examples/prometheus_lattice/lib/mix_console.tona`)

- **Dedicated Character FX per Instrument Family**:
  - `tine_piano`: `Phaser { stages: 6, rate: 0.24.hz, depth: 0.58, feedback: 0.35, mix: 0.28 }` + `Chorus` + `AutoPan` (`0.18 Hz`) + `tine_filter` (`LowPass`).
  - `chicha_guitar`: `SpringReverb { tension: 0.68, damping: 0.42, mix: 0.34 }` + `PingPongDelay` (`3/16` dotted-8th).
  - `acid_bass`: Resonant `acid_filter` (`LowPass`, `q: 2.8`) + `Distortion` (`drive: 3.8`, `asym: 0.25`) + `Flanger { rate: 0.16.hz, depth: 0.48, feedback: 0.42, mix: 0.22 }`.
  - `detuned_bass`: `Chorus` (`3 voices`, `detune: 14.0`) + `Phaser` (`4 stages`, `0.19 Hz`) + `Distortion` (`drive: 2.6`).
  - `felted_piano` & `celesta`: `piano_filter` / `celesta_filter` + `Compressor` + `PingPongDelay` + `Reverb`.
  - `analog_brass`, `symphonic_strings`, `cathedral_choir`: `lead_filter` + `Chorus` + `Shimmer` (`shift: 12.0`, `mix: 0.24`) + `StereoImager`.
- **Master Console (`mix_console.tona`)**:
  - `SpectralDemask` (keyed from `kick_body` + `kick_sub`) carving `70–95 Hz` dynamically from the bass bus.
  - `MonoMaker { crossover: 120.hz, mono_amount: 1.0 }` ensuring rock-solid mono sub-bass.
  - `TapeEffect` (`drive: 1.12`, `warmth: 0.32`) + 4-band `MultibandCompressor` + `Limiter` (`ceiling: 0.92`, `release: 50.ms`).

### 8.3 Intimate Breakdown Sanctuaries in Every Movement (Macro-Dynamic Breathing)

To create genuine emotional contrast between intimate chamber moments and full-spectrum tutti drops (while keeping small-speaker Crest Factor `<= 16.0 dB` via a gentle `kick_sub`/`kick_body` heartbeat and warm `sub_bass`/`upright_bass`/`tine_piano` bed), each movement includes a dedicated drumless/stripped sanctuary passage:

1. **Mvt I**: `#mvt01_bourdon_whisper` — Solo felted piano, celesta bell triads, cathedral choir, and deep `D2` upright/sub bourdon heartbeat.
2. **Mvt II**: Suspended Dorian organ/tine-piano pad, celesta sonar ping, and lyrical `chicha_guitar` + `analog_brass` lament.
3. **Mvt III**: Intimate acoustic _quiebre_ (upright bass tumbao, whispered guacharaca, spring-reverb guitar, and saxophone).
4. **Mvt IV**: Chamber meditation (`celesta` refrain, `solo_sax` breath, and warm `Fm9` tine piano).
5. **Mvt V**: Late-night speakeasy breakdown (walking upright bass, brushed rim, stride piano, and muted clarinet/sax).
6. **Mvt VI**: Candlelit Baroque sanctuary (harpsichord/celesta, pipe-organ choir, and D-minor pedal bass before the 4-bass complextro drop).
7. **Mvt VII**: Deep sub-bass & filtered `850 Hz` acid cavern before the `4200 Hz` furnace climax.
8. **Mvt VIII**: Intimate felted piano & celesta chamber sanctuary.
9. **Mvt IX**: Weightless liquid drum & bass horizon (warm tine piano, celesta refrain, lyrical sax, and deep sub glide).
10. **Mvt X**: Suspended celesta, felted piano, and cathedral choir sanctuary before the Allegretto-rhythm march and Grand Tutti.
11. **Mvt XI**: Final whispered solo piano & celesta sanctuary before the eternal `D2` bourdon bell closes the 55-minute circle.

### 8.4 100% Continuous Filter Cutoff Handoffs Across All 54 Sections

Every automated filter (`piano_filter`, `tine_filter`, `celesta_filter`, `lead_filter`, `brass_filter`, `acid_filter`, `funk_bass_filter`, `upright_filter`, `violin_filter`) maintains exact mathematical continuity (`Section[k].to == Section[k+1].from`) across all 54 sections and all 10 movement-to-movement boundaries (`Mvt I -> II -> III -> IV -> V -> VI -> VII -> VIII -> IX -> X -> XI`), guaranteeing zero step-jumps or timbral discontinuities across the entire 55-minute render.
