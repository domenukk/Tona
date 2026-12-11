---
name: genre_sound_engineering
description: Multi-genre studio-grade production blueprints and universal acoustic pillars in Tona for eliminating ringtone timbres, 200-500 Hz mud, tail wash, and weak mobile translation. Use when planning a full-genre production (techno, house, EDM, cinematic, pop, lo-fi) or fixing amateur arrangement/timbre flaws. Don't use for dubstep-specific wobble/drop templates (use dubstep_tona), pure CLI/grammar reference (use tona), or low-level Rust DSP node coding (use dsp_module_development).
---

# Genre Sound Engineering & Production Mastery in Tona

This skill codifies the acoustic physics, synthesizer architectures, drum programming, arrangement curves, and mastering workflows that bridge the gap between mediocre initial renders and studio-grade audio in Tona.

---

## 1. The Anatomy of Initial Failure vs. Master Quality

First-generation music prompts frequently produce disappointing results. Understanding the exact acoustic root causes allows engineers and autonomous agents to bypass these traps on the first pass.

### The Pathology & Remedy Matrix

| Dimension              | Initial Render Failure Mode ("Didn't Sound Good")                                                                                                 | Master Quality Engineering ("Really Good")                                                                                                                                                                                                       | Acoustic Root Cause                                                                                                                                  |
| :--------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------ | :----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :--------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Synthesizer Timbre** | **The Ringtone / Chiptune Trap**: Hollow 8-bit sound, shrill additive bell tones, or flat static waveforms.                                       | **Asymmetric Unison & Physical Partials**: 5-oscillator asymmetric unison spread, pure sinusoidal physical partials with individual exponential decay, and warm analog saturation.                                                               | Symmetrical unison cancels detune slopes into hollow PWM squares; naive pulse/triangle oscillators lack harmonic density.                            |
| **Low-End Integrity**  | **The Vanishing / Mud Trap**: Sub-bass disappears on mobile and laptop speakers; low end rumbles as a muddy, phase-canceled blur.                 | **Phase-Locked Mono Sub + Upper Harmonics**: Dedicated pure sine sub (<90 Hz) locked to mono below 120 Hz, plus saturated 2nd/3rd harmonics (85–320 Hz) for small-speaker translation.                                                           | Small transducers roll off sharply below 180 Hz; auditory cortex requires coherent upper harmonics to psychoacoustically synthesize the fundamental. |
| **Drum Dynamics**      | **The Polka & Tail-Wash Trap**: Rigid 4/4 beats where half-time or syncopation belongs; 16th-note drum roll builds blur into white-noise static.  | **Genre-Specific DNA & Dedicated Roll Voices**: Half-time stomp for dubstep, 19-voice kits for breakbeats, 3-layer 200 Hz tuned snares, and dedicated short-decay (`0.16s`) roll snares.                                                         | Standard drop snares have long decays (250 ms); playing them as 16th notes (107 ms) causes tails to overlap into noise hash.                         |
| **Frequency Space**    | **The 200–500 Hz Mud Wall**: Stems fight for midrange space; sustained pads drown out leads; compressors choke into -25 dB gain reduction.        | **Dynamic Carving & Negative Space**: High-pass filtering on all non-bass tracks (>160–350 Hz), surgical -5 dB mud scoop at 250–480 Hz, and dual-bus sidechaining (deep pump for pads, gentle ducking for leads).                                | Unfiltered low-mids accumulate incoherently, triggering broadband compressor pumping that mutes melodic clarity.                                     |
| **Tension & Release**  | **The Monotonous Wall of Sound**: Arrangements start loud and stay loud; builds merely pile on tracks without changing rhythm; drops lack impact. | **Metric Gear Shifts & Pre-Drop Air-Pockets**: Accelerating metric gears (half $\rightarrow$ 4x4 $\rightarrow$ 8ths $\rightarrow$ 16ths $\rightarrow$ ratchets), followed by 1 to 2 beats of **total drum silence** right before the drop slams. | Impact requires contrast; silence immediately prior to a drop resets auditory adaptation, multiplying perceived impact.                              |
| **Multi-Device Mix**   | **The Tinny Laptop / Phone Fatigue Trap**: Track sounds full on studio subwoofers but tinny, harsh, and grating on laptops and smartphones.       | **Translation at the Source**: Bass harmonics at 100–350 Hz for small speakers, harsh parts fixed on their own bus, and one light master (the engine `MasterBus`) instead of a stacked limiter chain.                                            | Small speakers roll off below 180–250 Hz, so a pure sub vanishes; a master notch tuned to one speaker dulls every other system.                      |

---

## 2. The 6 Universal Acoustic Pillars

Regardless of genre (electronic, breakbeat, ambient, acoustic), professional productions adhere to six non-negotiable principles.

### Pillar I: Anti-Ringtone Timbre & Intro Architecture

Never let bare, un-detuned, single-oscillator patches (`#piano`, `#pluck`, `#triangle`, `#pulse`, flat `#strings`) carry an opening, build, breakdown, or outro alone — that is the #1 cause of the **"polyphonic ringtone" / dry MIDI** failure mode.

1. **Band-Limited Motion + Texture (The 4-Layer Atmospheric Stack)**:
   Every cinematic intro, build, breakdown, or outro needs **depth, movement, harmonic density, and air** — NEVER a dry synth pluck playing a naked arpeggio over empty silence:
   - **Full-Bandwidth Supersaw + Spectral Wavetable Wall** (`PolySynth(waveform: #saw, waveform_secondary: #pulse, unison: 0.85..0.94, osc_detune: 0.11..0.14, spread: 0.65..0.72, filter_type: #svf_lp, cutoff: 14khz..16.5khz)` layered with `Wavetable(morph: 0.50..0.60, spectral_morph: 1, unison: 5..6)` and `Additive(partials_count: 12, blur: 0.5, shimmer: 0.5)`): Never rely on `#brass`/`#horns` (additive ceiling at harmonic 7) or double-stacked `< 4 kHz` `#ladder24` filters for modern electronic chords/leads, or they read as muffled General-MIDI ringtones.
   - **Silky 5–16.5 kHz Atmospheric & Vocal Air**: Layer `Voice(voice: #soprano, vowel: #aah, breath: 0.22, formant: 2..4)` through `Exciter(freq: 3.8khz)` + `Shimmer` + low-damping `Reverb(damp: 0.18..0.24)` alongside high-passed `Noise(color: #pink, hpf: 4khz, lpf: 16.5khz)` so openings and bridges sparkle up to 16 kHz from `0.0 s`.
   - **Evolving Wide Reese + Pre-Drop Sub Evacuation**: Sweep an `#svf_lp` Reese (`cutoff: 1.8khz -> 6khz`, `.mono_maker(135hz)`) in intros/bridges, then cut `< 160 Hz` sub during the second half of builds while sweeping a `2.2 -> 16.5 kHz` stereo noise riser so the drop hits with maximum low-end and full-spectrum contrast.
   - **Phrase Architecture Over Ringtone Chatter**: Write sustained, breathing long-tone hooks (3–5 notes per 4 bars with `45..65 ms` portamento glide, delayed `<= 0.04` vibrato, dotted-8th `ping_pong`, and `Shimmer`) over sidechained chord walls — never busy 16th-note single-oscillator arps/leads crowding `1–3 kHz`.

```tona
// Verified anti-ringtone intro/breakdown texture stack (zero dry MIDI piano/pluck)

pad_lfo = Lfo(rate: 1/8, shape: #triangle, depth: 0.24)

storm_brass = PolySynth(
    voices: 8,
    waveform: #saw,
    waveform_secondary: #horns,
    osc_mix: 0.44,
    unison: 0.72,
    detune: 0.085,
    spread: 0.64,
    timbre: 0.68,
    filter_type: #ladder24,
    cutoff: 1.8khz,
    res: 0.2,
    attack: 95ms,
    decay: 750ms,
    sustain: 0.84,
    release: 380ms,
    vibrato_rate: 4.8hz,
    vibrato_depth: 0.025,
    vibrato_delay: 300ms,
    drive: 0.26,
    gain: 0.22,
)
brass_flt = LadderFilter(cutoff: 920hz, res: 0.22, drive: 1.15, oversample: 1)

choir_cloud = PolySynth(
    voices: 6,
    waveform: #choir,
    waveform_secondary: #strings,
    osc_mix: 0.38,
    unison: 0.48,
    detune: 0.06,
    spread: 0.66,
    filter_type: #svf_lp,
    cutoff: 2.3khz,
    attack: 260ms,
    decay: 1.4s,
    sustain: 0.82,
    release: 520ms,
    vibrato_rate: 4.8hz,
    vibrato_depth: 0.028,
    vibrato_delay: 340ms,
    gain: 0.18,
)
    .hpf(290hz)
    .formant(vowel: #o, res: 0.34)
    .phaser(rate: 0.24hz, depth: 0.32, feedback: 0.22, stages: 4, mix: 0.24)
    .shimmer(size: 0.76, shimmer: 0.44, mix: 0.24)
    .reverb(room: 0.7, decay: 0.62, damp: 0.44, pre_delay: 26ms, width: 1.35, mix: 0.34)
    .lpf(7.6khz)

cinema_lead = PolySynth(
    voices: 1,
    waveform: #saw,
    waveform_secondary: #pulse,
    osc_mix: 0.34,
    unison: 0.62,
    detune: 0.068,
    spread: 0.52,
    filter_type: #ladder24,
    cutoff: 1.55khz,
    res: 0.16,
    attack: 18ms,
    decay: 600ms,
    sustain: 0.84,
    release: 260ms,
    glide: 22ms,
    vibrato_rate: 5.1hz,
    vibrato_depth: 0.032,
    vibrato_delay: 240ms,
    drive: 0.22,
    gain: 0.18,
)
    .hpf(280hz)
    .ping_pong(time: 3/16, feedback: 0.34, mix: 0.28)
    .reverb(room: 0.68, decay: 0.6, damp: 0.42, pre_delay: 20ms, width: 1.34, mix: 0.36)
    .lpf(7.8khz)

pad_lfo -> brass_flt.cutoff
storm_brass -> brass_flt
choir_cloud -> out
cinema_lead -> out
```

- **Polyphonic Chords & Leads**: Combine dual oscillators with controlled detune (`0.06..0.09` for pure intonation) and `unison` stereo spread (`0.48..0.78`):

```tona
supersaw_lead = PolySynth(
    waveform: #saw,
    waveform_secondary: #pulse,
    osc_mix: 0.38,
    unison: 0.78,
    detune: 0.08,
    timbre: 0.7,
    cutoff: 4.2khz,
    res: 0.24,
    env_mod: 12semitones,
    attack: 6ms,
    decay: 180ms,
    sustain: 0.75,
    release: 90ms,
    glide: 24ms,
    drive: 0.3,
    gain: 0.82,
)
```

- **FM Ratios & Anti-Click Guards**:
  - Use **strictly integer FM ratios** (`1, 2, 3, 4`) for pitched bass & horn melodies. Inharmonic ratios (`3.13 / 5.01`, `2.76 / 5.4`) produce jarring detuned clangs and bells — keep them strictly out of melodic tracks.
  - Keep `fm_depth` bounded (`0.26..0.38`, `feedback: 0.02..0.08`; in Tona `1.0 = 2π rad`). Prefer band-limited **`PolySynth`** (`#saw/#pulse` + `#ladder24`) over raw stacked `Synth(#saw/#square)` into hot `Comb`/`Distortion` to avoid isolated `> 6 kHz` derivative clicks.
  - **Full-Bandwidth Anti-Blanket Rule**: Never choke modern mid-basses at `2.8–4.4 kHz` or leads/pads at `6.8 kHz` — that drapes a muffled blanket over the whole mix (`-4 dB/oct` slope). Instead use `oversample: 1` nonlinear stages, `Exciter(freq: 3.8..4.5khz)`, 3-band `MultibandCompressor` sheen, envelope-gated `5–15.5 kHz` noise fizz on growls/snares, `13–15.5 kHz` hats/rides/shakers, and `15–16.8 kHz` ultrasonic guard LPFs, targeting a `-1.5 to -0.3 dB/oct` `1–8 kHz` slope and `-8 to -4 dB` `16 kHz` air without `2.5–3.5 kHz` harshness (`Laptop Harshness <= 1.2`).
  - **Single `StereoImager` & Mono-Safe Noise Rule**: Never cascade two `StereoImager` nodes both configured with `freq_width > 0` (`sub-bus -> master`). Keep per-stem solo L/R correlation `>= +0.35` (`spread <= 0.42`, `chorus mix <= 0.24`, `reverb width <= 0.88`, `Noise(width: 0.35..0.45)`, and `.stereo_imager(width: 0.65..0.75)` after wide 6-singer `Voice(voice: #choir)` pads/chops).
  - **Physical `Reverb` `rt60` & Mono-Safe Plate Width**: Use `Reverb(mode: #plate | #hall, rt60: 0.8s..2.2s, pre_delay: 14..26ms, damp: 0.32..0.44, width: 0.80..0.92)` for sample-rate-exact physical decay without anti-phase early reflections or transition wash.
  - **Intonation, Slop & Vocal Hook Realism**: Keep `vibrato_depth <= 0.04` and `slop <= 0.22` on melodic leads/strings (higher values read as sour/seasick in blind listening). In high-tempo festival/club tracks, prefer 6-singer wordless `Voice(voice: #choir, vowel: #aah | #ooh)` call-and-response chops placed in the lead's breath pockets over full-sentence speech-resynthesized vocals, and reserve `-2.0..-2.2 dBTP` master ceiling with `ffmpeg -c:a aac -aac_coder twoloop -b:a 320k -cutoff 20000` so lossy M4A/MP3 exports never reconstruct inter-sample DAC peaks.

---

### Pillar II: Sub-Bass & Harmonic Translation

1. **Sub Fundamental**: Generate the fundamental (35–85 Hz) with a dedicated `#sine` or saturated `#triangle` synth.
2. **Mono Summing**: Sum low frequencies below 120 Hz to mono using `MonoMaker(crossover: 120hz, mono_amount: 1.0)`.
3. **Upper Harmonics**: Saturate sub-bass (`drive: 0.30..0.40`) up to 320 Hz. This guarantees mobile devices reproduce the perceived pitch.
4. **Spectral Demasking**: Key `SpectralDemask(amount: 0.65)` with the kick drum to dynamically carve out conflicting sub frequencies.

---

### Pillar III: 200–500 Hz Mud Scooping & Dual Sidechains

- **High-Pass Non-Bass**: Every pad, lead, vocal, and cymbal must high-pass above 160–350 Hz.
- **Low-Mid Mud Scoop**: Apply -4.0 to -7.5 dB attenuation around 340–480 Hz on the parts that pile up there (pads, mid-basses). Keep any master-bus cut gentle (-1.5 to -2 dB): a deep master scoop hollows out every part at once.
- **Dual-Bus Sidechaining**: Never route leads and pads into the same deep sidechain compressor. Split them:
  - `pad_sc`: Deep pumping (`threshold: -24 dB, ratio: 10:1, attack: 1 ms, release: 110 ms`).
  - `lead_sc`: Gentle pocket ducking (`threshold: -18.5 dB, ratio: 2.5:1, attack: 8 ms, release: 70 ms`), preventing lead notes from squeaking.

```tona
kick = Drum(#kick, pitch: 0.22, decay: 450ms, punch: 1)
pad_sc = Compressor(
    thresh: -24db,
    ratio: 10,
    attack: 1ms,
    release: 110ms,
    sidechain_hpf: 20hz,
    makeup: 0db,
)
lead_sc = Compressor(
    thresh: -18.5db,
    ratio: 2.5,
    attack: 8ms,
    release: 70ms,
    sidechain_hpf: 20hz,
    makeup: 0db,
)
pad_synth  = PolySynth(waveform: #pad, cutoff: 2.2khz)
lead_synth = PolySynth(waveform: #saw, cutoff: 3.8khz)

kick -> pad_sc.sidechain
kick -> lead_sc.sidechain
pad_synth -> pad_sc
lead_synth -> lead_sc
kick -> out
```

---

### Pillar IV: 3-Layer Tuned Drums & Dedicated Roll Voices

A powerful drum sound requires layered components rather than single raw samples:

- **Kick**: Low-end pitch dive (45–55 Hz) + beater click (1.8–2.5 kHz).
- **Snare Cannon**: Transient crack + tuned fundamental body (196 Hz G3 for dubstep; 180–220 Hz for house/rave) + stereo clap with 10 ms pre-delay reverb:

```tona
snare_snap = Drum(#snare, pitch: 0.4, decay: 450ms, tone: 0.6, punch: 0.98, gain: 0.82)
snare_body = Synth(
    waveform: #triangle,
    cutoff: 950hz,
    res: 0.68,
    attack: 1ms,
    decay: 145ms,
    sustain: 0,
    release: 45ms,
    gain: 0.74,
)
snare_clap = Drum(#clap, pitch: 0.52, decay: 540ms, tone: 0.66, gain: 0.8)
snare_verb = Reverb(room: 0.42, decay: 0.38, damp: 0.58, pre_delay: 10ms, mix: 0.2)
snare_eq = Eq(
    low_freq: 196hz,
    low: 1.5db,
    peak1_freq: 380hz,
    peak1_gain: -3.5db,
    peak1_q: 1.2,
    peak2_freq: 2.6khz,
    peak2_gain: -10.5db,
    peak2_q: 1.2,
    high_freq: 6.2khz,
    high: 0.5db,
)

snare_snap -> snare_eq
snare_body -> snare_eq
snare_clap -> snare_verb -> snare_eq
snare_eq -> out
```

- **Roll Snare**: Drop snares have 200–300 ms decays that wash into mud during 16th-note builds. Always create a dedicated `snare_roll` with short decay (`140..180ms`):

```tona
kick       = Drum(#kick, pitch: 0.22, decay: 450ms, punch: 1)
snare_roll = Drum(#snare, pitch: 0.48, decay: 160ms, tone: 0.62, punch: 0.85, gain: 0.7)

#metric_build 4bars {
    kick       [ X _ _ _  X _ _ _  X _ _ _  X _ _ _
               | X _ _ _  X _ _ _  X _ _ _  X _ _ _
               | X _ X _  X _ X _  X _ X _  X _ X _
               | X _ _ _  X _ _ _  _ _ _ _  _ _ _ _ ].vel(0.96)
    snare_roll [ X _ _ _  X _ _ _  X _ _ _  X _ _ _
               | x _ x _  x _ x _  x _ x _  x _ x _
               | x X x X  x X x X  x X x X  x X x X
               | X X X X  X X X X  _ _ _ _  _ _ _ _ ].vel(0.72)
}

song {
    #metric_build
}
```

---

### Pillar V: Translation and a Light Master

A production must translate across club sound systems, car stereos, laptops, and smartphones. Translation is built in the mix, not carved into the master:

- **Bass harmonics**: Small speakers roll off below 180–250 Hz. Give the bass energy at 100–350 Hz (saturation, a saw/pulse layer) so the bassline survives without the sub.
- **Fix harshness where it starts**: If a lead or hat is harsh, lower its resonance or cut on its own bus. Do not notch 2.6–3.2 kHz on the master to flatter one simulated speaker.
- **One master, used lightly**: `out` is already the engine `MasterBus` (spectrally flat `0db` EQ, mono below `120hz`, gentle `1.5:1` glue compression, `-1.2db` true-peak ceiling, with exciter, balancer, and loudness normaliser off by default). Declare `master = MasterBus(...)` to keep `#transparent` explicitly or opt into `#club` / `#warm` / `#dynamic` / `#cinematic`. A compressor, tape stage, and limiter chained in front of it masters the track twice (`W015`).
- **Limiter-load check**: With `loudness_off: 1`, lower the whole mix by 6 dB in front of `out` (an `Amplifier(gain: 0.5)`) and re-render the loudest section. If the output falls by much less than 6 LU, the limiter was hiding the rest. Keep that shortfall under 3.0 dB (`tona-render --analyze` reports `Master Limiter Load` directly).
- **Overdriven-master symptom**: When several parts each solo within about 1.5 LU of the full mix, the limiter is squeezing everything to one level. Turn the mix down into the master; do not nudge single parts to get past a meter.

```tona
// The engine master: flat 0 dB EQ, mono below 120 Hz, 1.5:1 glue, -1.2 dBTP ceiling.

master = MasterBus(preset: #transparent)
```

Opt-in genre presets (`preset: #club | #warm | #dynamic | #cinematic`) enable tonal EQ contouring, exciter presence, and slow programme loudness normalisation (about 8 s); for static full-song loudness targeting without section pumping, pass `--target-lufs <LUFS>` to `tona-render`.

### Pillar VI: Harmonic Lock, Pleasing Melodies & Ear Audition

Numbers (`LUFS`, crest, `100/100` translation) do **not** check if a chord clashes or a melody sounds robotic. Before declaring any track finished:

1. **Shared Chord Table (Zero Bitonal Splits)**: Every simultaneous pitched layer (`bass` / `Reese`, `brass` / `pad`, `choir`, `lead`, and `build teaser`) MUST lock to the exact same chord on every bar. Never switch a chord mid-bar (`Gb -> Fm`) while a choir or pad holds the prior chord across the full bar — that grinds three simultaneous minor-2nd clashes.
2. **Never Reuse a Melody Across a Different Progression**: A 4-bar hook written for `Fm | Db | Bbm | C` will clash harshly if pasted over `Fm | Db | Ab | Eb` (or `Fm | Db | Eb | Fm`). Pair every melody variable with the exact progression it was composed over.
3. **Strong-Beat Chord Tones & Consonance Rules**:
   - Land strong beats (`1` and `3`) on triad/7th/9th chord tones (`1, 3, 5, maj7/b7, 9`). Use neighboring scale steps (`4 -> 3`, `6 -> 5`) on weak beats with immediate resolution.
   - Avoid sustained **minor-2nd (`m2`)** or **tritone** rubs between held melody notes and accompanying triads (e.g., `E` natural against `Fm`, `Gb` against `G`/`Eb` or `C`).
   - Reserve chromatic/Phrygian bass tension (`b2`, e.g., `Gb` in `F` minor) for **solo bass drop sections** where no harmonic chord wall or melodic lead overlaps.
4. **Build/Drop Dynamic Contrast**: Keep build-up drums and risers **`1.5..4 dB` quieter** in RMS than the drops so drops actually expand in volume and stereo width (`analyze_audio.py` must find a real drop, not a build snare roll, as the loudest `8 s` window).
5. **Safe Audio Audition (Keep Raw Audio Out of Text Context)**: Never sign off solely on numeric meters, and do **not** attach raw `.wav`/`.mp3`/`.flac`/`.ogg` binary audio files directly into the main text conversation (text-only models and downstream verifiers may reject multimodal audio blobs in persistent transcripts). Instead, inspect visual spectrograms and section charts (`tona-render --listen <DIR>` -> `arrangement.png`, `spectrum.png`, or `ffmpeg showspectrumpic` PNGs), run isolated audio critique via `scripts/listen_critic.py` (or an isolated audio-capable subagent with known-answer identical + degraded controls), verify `scripts/analyze_audio.py --device-check`, and share rendered excerpts with the user.

---

## 3. The Universal Prompting Formula

To produce master-grade tracks on generation pass #1, prompts must specify musical and acoustic constraints rather than generic genre labels. Before writing code, **research the target genre** (use web search when available) to verify authentic BPM ranges, groove/swing feel, modal/harmonic conventions, signature instrumentation, and arrangement arcs — never default to generic 128 BPM C-minor templates. Keep `.tona` scripts concise using `stdlib/` shorthands (`use`, `kit:`, `.four()`, `.backbeat()`, `harmony`, `.follow()`, `.roll()`, `.vel()`) while crafting signature leads, basses, and textures from scratch (`PolySynth`, `Fm`, `Waveguide`, `ModalSynth`, `NeuralAmp`) with purposeful ADSR envelopes, filter sculpting, and real dynamic contrast (do not pin every part to 100% loudness).

### The 6-Part Specification Blueprint

When prompting for a composition in Tona, include:

1. **Tempo & Rhythmic Pulse**: Explicit BPM, time signature, and feel (e.g., `140 BPM half-time pulse`, `128 BPM 4-on-the-floor`, `175 BPM breakbeat roll`).
2. **Drum Architecture**: Layered kick (sub dive + click), 3-layer snare (transient + tuned fundamental + stereo clap), and dedicated short-decay roll voice.
3. **Anti-Ringtone Synths**: Demand multi-oscillator detuned unison (`PolySynth` with `#saw` + `#pulse`, `unison: 0.75..0.90`), warm analog drive (`0.3..0.5`), and explicit filter ADSR envelopes.
4. **Spatial Carving**: Require high-pass filters on non-bass tracks (>180 Hz), low-mid mud scoop at 350–450 Hz, and kick/snare keyed sidechain compressors.
5. **Arrangement & Contrast**: Require metric gear acceleration in builds and a 1-to-2 beat pre-drop silence (air-pocket) before drop impacts.
6. **Mastering Translation**: Mandate mono sub (<120 Hz), bass harmonics at 100–350 Hz for small speakers, one light master (the engine `MasterBus`, limiter working about 3 dB or less on the loudest section), and target integrated loudness (`-11 to -14 LUFS`).

---

## 4. Genre Blueprints & Production Recipes

Complete compile-verified, Studio-Grade-rendered genre blueprints live under `references/`:

| Genre                               | BPM | Path                                            |
| :---------------------------------- | :-: | :---------------------------------------------- |
| Peak-Time Warehouse Techno & Acid   | 138 | `references/blueprint_techno_138.md`            |
| Progressive House & Melodic EDM     | 128 | `references/blueprint_progressive_house_128.md` |
| Heavy 140 BPM Dubstep & Hybrid Trap | 140 | `../dubstep_tona/SKILL.md`                      |

### Deriving a Blueprint for a Genre Without One

The blueprints above cover a small part of electronic dance music. For any other brief (funk, jazz fusion, surf, reggae, folk, film score, a blend of several) fill in this sheet before writing code. Trace every line to a reference you looked up or to a convention you can state, not to the nearest existing example song:

1. **Tempo and feel**: BPM range, straight or swung (and how much), where the backbeat sits, which part carries the groove.
2. **Harmony**: key and mode, typical progressions, chord extensions, how often the chord changes.
3. **Instrument roles**: for drums, bass, harmony, lead and colour, which instrument plays the role, in which register, with which playing style.
4. **Two or three signature sounds**: the sounds a listener would name the genre by, and what makes them (envelope shape, filter movement, an effect). Build these yourself with `../sound_design/SKILL.md`; supporting parts can stay close to a preset.
5. **Arrangement habits**: section lengths, how intensity rises and falls, how sections hand over, how the piece ends.
6. **Mix habits**: drum level against bass, how dry or wet, how wide, loudness target.
7. **What the genre leaves out**: devices from other genres that would sound wrong here (for example risers and sidechain pumping in an acoustic style).

For a blend, fill one sheet per genre and then decide role by role which genre supplies it. A blend that takes the drums, bass, harmony and lead from one genre and only a texture from the others will sound like that one genre.

The sheet is a planning aid, not a quota. Two songs in the same genre should still differ in key, progression, instrumentation and form.

---

## 5. Diagnostic Repair Matrix

When auditioning or analyzing a track, use these targeted remedies:

| Symptom                                          | Diagnostic Diagnosis                                                                         | Corrective Action & Prompt Directive                                                                                                                                                              |
| :----------------------------------------------- | :------------------------------------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **Opening sounds like a polyphonic ringtone**    | Naked `#piano`, `#pluck`, `#triangle`, or flat `#strings` playing rigid dry MIDI notes.      | Replace with the 4-layer stack: unison horn/supersaw wall (`#saw + #horns` + LFO `LadderFilter` + `.strum()` + `GrainDelay`), `#choir` formant shimmer, glowing Reese sub drone, pink-noise wind. |
| **Melody sounds sour, sharp, or whale-like**     | Over-detuned chord/lead (`detune >= 0.14`), deep `vibrato_depth`, or sluggish `glide`.       | Keep `detune <= 0.09` (pads) / `<= 0.075` (leads), `vibrato_depth <= 0.04` with `180..320 ms` delay, melodic `glide: 18..30 ms`, and strictly integer FM ratios (`1, 2, 3, 4`).                   |
| **Melody clashes / sounds off in places**        | Mid-bar bitonal chord split, reused melody over different chords, or `b2`/tritone rub.       | Audit every bar with a chord table (`bass` + `pad` + `choir` + `lead`). Keep strong beats on chord tones (`1, 3, 5, 7, 9`); isolate `b2` Phrygian grit inside chord-free bass pockets.            |
| **Track feels cluttered / indistinct**           | Unfiltered low-mids in pads and leads piling up with bass overtones.                         | Insert `HighPass(cutoff: 220hz)` on all non-bass tracks. Cut `380 Hz` on the pad/lead buses; keep `Reverb` `room`/`decay <= 0.74`.                                                                |
| **Hollow / out-of-phase mono fold-down**         | Two `StereoImager` nodes both configured with `freq_width > 0` chained in series.            | Keep at most ONE `StereoImager(haas_ms: 0ms, freq_width: 0.22..0.28)` on the master bus; widen sub-buses with `Chorus`, unison `spread`, or `PingPongDelay`.                                      |
| **Isolated HF clicks (`tona-render --analyze`)** | Raw `Synth(#saw/#square)` into hot `Comb`/`Distortion`, or un-filtered `GrainDelay`.         | Use `PolySynth` (`#ladder24`), soften `attack >= 7..12 ms`, ease `tanh` `drive`, and add a trailing `LowPass` (`2.8..4.4 kHz` bass, `6.8..7.8 kHz` post-`GrainDelay` leads).                      |
| **Drum roll sounds like white noise**            | Drop snare decay is too long, causing 16th-note tails to smear together.                     | Instantiate `snare_roll = Drum(#snare, decay: 0.12..0.16, punch: 0.80)`. Accelerate metric gears ending in 2 beats of dead air; keep roll velocity below drop RMS.                                |
| **Lead sounds like a phone ringtone**            | Single-oscillator `#triangle` or dry sine/piano patch with no unison, filter motion, or air. | Switch to `PolySynth(waveform: #saw, waveform_secondary: #pulse, unison: 0.62..0.78, detune: 0.07..0.08, drive: 0.25)` through `#ladder24`, `ping_pong`, and `Reverb`.                            |
| **Sub disappears on phone speakers**             | Pure sub sine waves have no energy above 80 Hz; phone speakers roll off below 180 Hz.        | Add harmonic saturation (`drive: 0.35..0.48`, `saturate`, `lpf: 310hz`) on sub-bass; ensure `missing_fundamental_ratio >= 0.35`.                                                                  |
| **Pumping sounds erratic and hiccupy**           | Leads are routed into a deep, aggressive pad sidechain compressor.                           | Split into dual sidechains: `pad_sc` (`-10 dB` deep pump) and `lead_sc` (`-2.5 dB` gentle pocket ducking with `6..8 ms` attack).                                                                  |
| **Build-up drop lacks impact**                   | Build-up kick/snare roll matches or exceeds drop RMS; no air pocket before beat 1.           | Lower build drum velocities `2..4 dB` under the drop and insert 1–2 beats of complete silence (or a solo lead-in bass whip) right before beat 1 of the drop.                                      |
