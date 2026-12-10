# Poly Synth Module

The **Poly Synth** (`PolySynthNode`) is Tona's multi-timbral algorithmic and unison synthesizer. While `Synth` (`SynthNode`) models a discrete 3-oscillator + sub + noise analog subtractive synthesizer, **Poly Synth** provides **23 synthesis patches (`PolySynthPatch`)**: classic band-limited waveforms (`Saw`, `Pulse`, `Triangle`, `Sine`, `Supersaw`), physical-modeling and additive timbres (`Pluck`, `Pad`, `Piano`, `Strings`, `TinePiano`, `Upright`, `Guitar`, `Vibes`, `Horns`, `Sax`, `Accordion`) and seven game SFX patches, combined with an internal 5-voice vintage or 7-voice festival supersaw unison engine per note, per-note pitch vibrato and first-class **MPE (MIDI Polyphonic Expression)** support.

## Features

- **23 Synthesis Patches (`waveform: 0..22`, plus aliases `23..25`)** — names in scripts may use the patch name or an alias (`#acid` → `Saw`; `#supersaw`, `#hypersaw` → `Supersaw`; `#choir`, `#vocal` → `Pad`; `#brass`, `#trumpet` → `Horns`; `#tine`, `#epiano`, `#reed_piano` → `TinePiano`; `#marimba` → `Vibes`; `#saxophone`, `#tenor_sax`, `#alto_sax`, `#reed` → `Sax`; `#accordion`, `#acordeon`, `#bandoneon`, `#musette` → `Accordion`):
  - `0: Saw` — Band-limited 8-point septic `PolyBLEP` sawtooth with top-octave `sinc^8` droop compensation (`16 kHz` flat to ideal `1/n`, C6 aliases `< -61 dBc`).
  - `1: Pulse` — Band-limited pulse/square wave with variable timbre modulation.
  - `2: Triangle` — Warm low-harmonic triangle wave.
  - `3: Sine` — Pure fundamental quarter-wave LUT sine oscillator (`fast_sin_norm`).
  - `4: Pluck` — Karplus-Strong style plucked string transient with natural high-frequency damping.
  - `5: Pad` — Lush detuned ensemble pad with warm slow attack.
  - `6: Piano` — Struck-string piano: 20 stretched (inharmonic) partials with a hammer-position comb, a velocity- and pitch-dependent felt-hammer low-pass (harder hits are brighter), a soundboard high-pass that keeps low notes' fundamentals weak like a real grand, a detuned second string on the lower partials, a hammer knock, and a natural pitch-dependent decay (T60 about 14 s at C2, 8 s at C4, 4 s at C6). Use a long envelope `decay` (8–18 s, `sustain: 0`) so the strings, not the envelope, set the decay.
  - `7: Strings` — Bowed string ensemble with slow partial drift.
  - `8: TinePiano` — Electric piano cantilevered steel-tine + fundamental synthesis.
  - `9: Upright` — Plucked double bass (pizzicato): 16 harmonic partials with a pluck-point comb, a fingertip low-pass that opens with velocity, a body high-pass that leaves fundamentals below about 64 Hz weak (E1–G1 speak through their octave like a real bass), a short body knock, and a natural pitch-dependent decay (T60 about 2.3 s at C2, upper partials fade first). Use a long envelope `decay` (about 24 s, `sustain: 0`). The `Piano` and `Upright` resonances are set in Hz, so both sound the same at 44.1, 48 and 96 kHz.
  - `10: Guitar` — Plucked steel-string guitar with inharmonic partials.
  - `11: Vibes` — Struck vibraphone / marimba bars.
  - `12: Horns` — Brass section with lip scoop and delayed vibrato.
  - `13: Sax` — Single-reed saxophone: twelve mode-locked harmonics whose upper-partial edge follows breath (note age) and `timbre`, with a tongued onset and bell radiation roll-off.
  - `14..20` — Game SFX patches (`Fire`, `Jump`, `PlaceSand`, `PlaceWater`, `PlaceFire`, `PlaceWall`, `Goal`).
  - `21: Accordion` — Three-reed musette accordion: detuned reeds beating against each other.
  - `22: Supersaw` — Wide 7-voice (`1` center + `6` detuned side saws) festival supersaw stack spanning `±32–38` cents with balanced side-voice power (`78%` side / `22%` center) and mono-safe stereo correlation (`corr >= +0.55`).
- **Per-Note Pitch Vibrato**:
  - `vibrato_rate` / `vibrato_depth` / `vibrato_delay` add a vibrato that restarts on every note, fades in smoothly and runs with a per-pitch phase offset (ensemble shimmer instead of lockstep wobble).
- **Pitch-Dependent Decay**:
  - `decay_keytrack` shortens the amp decay of higher notes and lengthens it for lower ones (`decay` is exact at C4), like real plucked and struck strings.
- **True Equal-Power Stereo Unison & Secondary Oscillator**:
  - `unison` layers four asymmetrically detuned copies (`+0.47`, `-0.97` Left; `-0.39`, `+1.13` Right) around each centered main oscillator using equal-power stereo pan angles scaled continuously by `spread` (`0.0..=1.0`, exact centered mono at `0.0`); `waveform_secondary`, `osc_mix`, and `detune` add a second oscillator, while `osc_sync` provides analytical 2-sample `PolyBLEP` hard sync and `fm_amount` adds zero-mean linear sinusoidal cross-modulation.
- **Per-Voice Multi-Topology ZDF Filter with 2× Half-Band Polyphase IIR Oversampling & Analog `slop`**:
  - Zero-delay feedback SVF, transistor ladder, dual-transistor Sallen-Key, and Diode ladder topologies with automatic zero-allocation 2× oversampling using 16th-order Cauer elliptic parallel-allpass half-band IIR filters (`> 106 dB` stopband rejection, `< 0.001 dB` passband ripple to `0.445 fs`, `~3.24`-sample base-rate round-trip DC group delay (`1.87` `A0` + `1.37` `A1` aligned on `process_pair`, `~0.068 ms` at 48 kHz; `~3.74` with the `0.5`-sample half-band stagger — unreported to host PDC)) once a topology's effective drive passes its measured aliasing threshold (SVF and diode `1.20`, Sallen-Key `1.40`, transistor ladder `1.55`), with `0.10` hysteresis and an 8-sample linear crossfade on mid-note rate flips, plus deterministic per-voice-slot `slop` tolerances (`±4 cents` pitch, `±4%` cutoff, `±6%` envelope decay/release).
- **First-Class MPE Support**:
  - Per-note channel pressure to gain (`mpe_p_gain`), per-note slide/timbre (`timbre`), and configurable MPE pitch bend range (`mpe_bend`, default `48` semitones).
- **Polyphonic Headroom & DC Blocking**:
  - Built-in polyphonic scaling (`POLY_HEADROOM_GAIN = 0.55`) and first-order high-pass DC blocker (`DC_BLOCK_COEFF = 0.9995`, ~5 Hz cutoff) prevent multi-voice chord accumulation clipping and DC offset drift.

---

## Signal Flow

```text
[MIDI / MPE Input] ─► [16-Voice Polyphonic Allocator]
                             │
                             ▼
      [OscillatorVoice: 22 Patches + Secondary Osc + 4 Unison Copies]
                             │
                             ▼
      [Per-Voice Cached SVF Low-Pass Filter (Cutoff + Q)]
                             │
                             ▼
             [ADSR Amplitude Envelope + MPE Gain]
                             │
                             ▼
     [Keyboard / Chord Stereo Placement ─► DC Blocker ─► Gain] ─► out
```

---

## Inputs

- **`in`**: MIDI events for synthesis.
- **`gain`**: Overall synth gain.
- **`cutoff`**: Filter Cutoff (Hz)
- **`resonance`**: Filter Resonance
- **`attack`**: Attack Time (s)
- **`decay`**: Decay Time (s)
- **`sustain`**: Sustain Level
- **`release`**: Release Time (s)
- **`waveform`**: Waveform (0=Saw, 1=Pulse, 2=Tri, 3=Sin, 4=Pluck, 5=Pad)
- **`timbre`**: Timbre / Brightness
- **`lfo_rate`**: LFO Rate in Hz
- **`lfo_depth`**: LFO Filter Cutoff Depth
- **`vibrato_rate`**: Per-note pitch vibrato rate (Hz)
- **`vibrato_depth`**: Pitch vibrato depth (semitones)
- **`vibrato_delay`**: Vibrato fade-in time after note onset (s)
- **`decay_keytrack`**: Amp decay keyboard tracking: decay time scales by (f / C4)^-k
- **`mpe_p_gain`**: Pressure to gain
- **`mpe_bend`**: MPE bend range
- **`pitch`**: Pitch scale factor (1.0 = normal)
- **`pan`**: Track stereo position (-1 = left, 1 = right)
- **`pitch_drift`**: Physical-model pitch tension/scoop drift depth (0.0 = off, 1.0 = default)

## Outputs

- **`out`**: Stereo synth output.

## Parameters

- **`gain`** (`0.0` – `8.0`, default `1.0`): Master output gain smoother target.
- **`cutoff`** (`20.0` – `20000.0 Hz`, default `20000.0`): Per-voice SVF low-pass filter cutoff frequency.
- **`resonance`** (`0.0` – `1.0`, default `0.0`): Filter resonance peak emphasis.
- **`attack`** (`0.0001` – `5.0 s`, default `0.005`): AHDSR envelope attack duration in seconds.
- **`hold`** (`0.0` – `10.0 s`, default `0.0`): AHDSR amplitude hold duration at peak level before decay begins.
- **`decay`** (`0.001` – `30.0 s`, default `0.2`): AHDSR envelope decay duration in seconds (supports long natural Piano and Upright tails).
- **`sustain`** (`0.0` – `1.0`, default `0.7`): ADSR envelope sustain amplitude level (`0.0` to `1.0`).
- **`release`** (`0.001` – `10.0 s`, default `0.25`): ADSR envelope release duration in seconds.
- **`waveform`** (`0` – `25`, default `0`): Selects the active `PolySynthPatch` synthesis algorithm (`0=Saw`, `1=Pulse`, `2=Tri`, `3=Sin`, `4=Pluck`, `5=Pad`, `6=Piano`, `7=Strings`, `8=TinePiano`, `9=Upright`, `10=Guitar`, `11=Vibes`, `12=Horns`, `13=Sax`, `14`–`20` = game SFX patches, `21=Accordion`, `22=Supersaw`).
- **`timbre`** (`0.0` – `1.0`, default `0.0`): Controls patch-specific timbral brightness, harmonic index, or pulse width.
- **`lfo_rate`** (`0.0` – `30.0 Hz`, default `0.0`): Filter modulation LFO rate in Hz.
- **`lfo_depth`** (`0.0` – `1.0`, default `0.0`): Depth of LFO modulation applied to filter cutoff.
- **`vibrato_rate`** (`0.0` – `12.0 Hz`, default `0.0`): Per-note pitch vibrato rate. The vibrato restarts with every note and each pitch gets its own phase, so chords shimmer like an ensemble instead of wobbling in lockstep.
- **`vibrato_depth`** (`0.0` – `2.0 semitones`, default `0.0`): Peak pitch deviation of the vibrato (`0.1`–`0.25` for strings and leads, `0.3`+ for expressive solos).
- **`vibrato_delay`** (`0.0` – `4.0 s`, default `0.0`): Smooth fade-in of the vibrato after note onset, so short notes stay straight and held notes bloom.
- **`decay_keytrack`** (`0.0` – `2.0`, default `0.0`): Amp decay keyboard tracking exponent `k`. The decay time is multiplied by `(f / C4)^-k`, so `decay` is exact at C4 (MIDI 60), and with `k = 1` it halves every octave up and doubles every octave down. Plucked and struck strings ring out faster the higher they play (violin and cello pizzicato measure about `k = 1.1`); `0.0` keeps the decay the same on every note.
- **`mpe_p_gain`** (`0.0` – `1.0`, default `0.0`): Sensitivity of MPE channel pressure (aftertouch) to voice amplitude.
- **`mpe_bend`** (`0.0` – `96.0 semitones`, default `48.0`): Pitch bend sensitivity range in semitones.
- **`pitch`** (`0.0001` – `16.0`, default `1.0`): Frequency multiplier / pitch ratio scaling factor (`1.0` = concert pitch).
- **`filter_type`** (`0` – `8`, default `0`): Per-voice ZDF filter topology (`0` / `#svf_lp`, `1` / `#svf_hp`, `2` / `#svf_bp`, `3` / `#svf_notch`, `4` / `#ladder_2p`, `5` / `#ladder_4p`, `6` / `#sallen_key_lp`, `7` / `#sallen_key_hp`, `8` / `#diode`).
- **`filter_env_amount`** (`-20000.0` – `+20000.0`, default `0.0`): Bipolar filter envelope modulation depth; magnitudes up to `96` are semitones, larger magnitudes are an additive depth in Hz.
- **`filter_attack`** (`0.0001` – `10.0 s`, default `0.005`): Filter AHDSR envelope attack time in seconds.
- **`filter_hold`** (`0.0` – `10.0 s`, default `0.0`): Filter AHDSR envelope hold time at peak level before decay begins.
- **`filter_decay`** (`0.001` – `10.0 s`, default `0.25`): Filter AHDSR envelope decay time in seconds.
- **`filter_sustain`** (`0.0` – `1.0`, default `0.0`): Filter ADSR envelope sustain level.
- **`filter_release`** (`0.001` – `10.0 s`, default `0.25`): Filter ADSR envelope release time in seconds.
- **`filter_keytrack`** (`0.0` – `1.0`, default `0.0`): Filter cutoff keyboard tracking ratio relative to C4 (MIDI 60).
- **`keyboard_pan`** (`0.0` – `1.0`, default `1.0`): Depth of the pitch-tracked stereo image (low notes left, high notes right, bass always centred). Use `1.0` for pianos and mallets, `0.0` for solo voices (sax, lead guitar, brass leads) that should stay centred however high they play. Chord-tone scatter is unaffected.
- **`attack_curve`** (`-1.0` – `1.0`, default `-0.35`): Amplitude & filter envelope attack curve tension (`-1.0` logarithmic to `+1.0` exponential).
- **`decay_curve`** (`-1.0` – `1.0`, default `0.45`): Amplitude & filter envelope decay curve tension.
- **`release_curve`** (`-1.0` – `1.0`, default `0.50`): Amplitude & filter envelope release curve tension.
- **`vel_to_amp`** (`0.0` – `1.0`, default `1.0`): Note velocity sensitivity to voice amplitude.
- **`vel_to_cutoff`** (`-48.0` – `48.0 semitones`, default `0.0`): Note velocity modulation of filter cutoff in semitones.
- **`vel_to_filter_env`** (`-1.0` – `1.0`, default `0.0`): Note velocity scaling of filter envelope depth.
- **`vel_to_attack`** (`-1.0` – `1.0`, default `0.0`): Note velocity scaling of attack time (negative = faster attack at higher velocity).
- **`vel_curve`** (`-1.0` – `1.0`, default `0.0`): Continuous MIDI velocity shaping curve (`-1.0` soft/logarithmic, `0.0` linear, `+1.0` hard/exponential).
- **`legato`** (`0.0` – `1.0`, default `0.0`): Single-trigger legato mode (`1.0` = overlapping notes glide without retriggering envelopes).
- **`unison`** (`0.0` – `1.0`, default `0.0`): Detune spread of the four unison copies around each note (`0` = off, `1.0` = up to ±0.85 %). `spread` / `stereo_spread` raise it to at least `0.65 × value`.
- **`spread`** (`0.0` – `1.0`, default `1.0`): Equal-power stereo unison width (`0.0` = exact centered mono across all unison copies, `1.0` = full equal-power stereo unison pan spread; `stereo_spread` alias).
- **`osc_detune`** (semitones, default `0.0`): Detune of the secondary oscillator (`detune` alias). Settings up to ±0.5 are scaled by 0.35 so they thicken the tone instead of beating.
- **`osc_mix`** (`0.0` – `1.0`, default `0.0`): Level of the secondary oscillator (`0` = main waveform only, `1` = `waveform_secondary` only; `mix` alias).
- **`glide`** (`0.0` – `5.0 s`, default `0.0`): Portamento / pitch glide time in seconds (`portamento` alias).
- **`mpe_p_cutoff`** (`-48.0` – `48.0 semitones`, default `0.0`): MPE per-note pressure modulation of filter cutoff in semitones.
- **`mpe_t_cutoff`** (`-48.0` – `48.0 semitones`, default `0.0`): MPE per-note slide (`CC74` timbre) modulation of filter cutoff in semitones.
- **`pan`** (`-1.0` – `1.0`, default `0.0`): Track stereo position (`-1` left, `+1` right).
- **`slop`** (`0.0` – `1.0`, default `0.0`): Deterministic per-voice analog component tolerance (`±4.0 cents` pitch, `±4.0%` filter cutoff, `±6.0%` envelope decay/release; `0.0` = exact digital precision).
- **`osc_sync`** (`0.0` – `1.0`, default `0.0`): Analytical 2-sample `PolyBLEP` hard oscillator sync sweeping slave ratio `1.0 + 3.0 * osc_sync` (`0.0` = bypass).
- **`fm_amount`** (`0.0` – `1.0`, default `0.0`): Zero-mean linear sinusoidal phase modulation depth from the modulator phase (`0.0` = bypass).
- **`unison_mode`** (`0` – `1`, default `0`): Unison voice-stack spread mode (`0` / `#vintage` = 5-voice analog ensemble up to `±14.6` cents; `1` / `#supersaw` = 7-voice festival supersaw up to `±37.4` cents, enabled automatically on `waveform: #supersaw`).
