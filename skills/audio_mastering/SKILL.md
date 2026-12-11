---
name: audio_mastering
description: Measure-first mastering and device-translation workflow for Tona renders. Use when mastering, gain-staging, or diagnosing brightness, mud, stereo width, limiter load, or laptop/phone translation from octave-band and solo-LUFS measurements. Don't use for writing .tona song structures (use tona_composition), initial signal-graph routing (use mixing_and_routing), or automated Rust QA test assertions (use audio_analysis_qa).
---

# Audio Mastering (measure, diagnose, correct)

Mastering here is a loop, not a preset:

1. **Measure** the render and run the per-section listening report (`tona-render --listen <DIR>`), then print the solo loudness of every main part (section 1b) so you know what actually dominates.
2. **Diagnose** each finding in context (arrangement arc, mute-one part audibility, solo balance, harmonic clashes, and tonal/device advisories in section 3), and let the critic tell you what it _hears_ (`listen_critic.py genre`) before asking it for scores.
3. **Correct** the musical cause (arrangement contrast, voicing, register separation, instrument filters) rather than mechanically tweaking numbers to clear a threshold.
4. **Re-render and verify** with `--listen`, `scripts/listen_critic.py`, and `scripts/analyze_audio.py --device-check`.
5. **Ask the user to listen.** Never claim a mix "sounds" good from numbers alone; report the measurements and share the rendered excerpts.

> [!IMPORTANT]
> Do not attach raw `.wav`/`.mp3`/`.flac`/`.ogg` audio files directly into the main text conversation context — text-only models or downstream verifiers may reject multimodal audio payloads in persistent transcripts. Instead, inspect `tona-render --listen <DIR>` (`arrangement.png` / `spectrum.png`, per-section arc, mute-one part audibility, solo LUFS/corr, harmonic clashes), run isolated multi-trial audio critique via `scripts/listen_critic.py` (with standard `GEMINI_API_KEY` or `OPENAI_API_KEY` / `OPENAI_BASE_URL`), and share the rendered excerpts with the user to listen.

---

## 1. Measure

```bash
# Render with the Rust analyzer (hygiene + tonal balance)
./target/release/tona-render song.tona -o /tmp/song.wav --analyze

# Per-section & mute-one part balance report, PNG charts, and section clips (.flac default; .mp3 with --features mp3)
./target/release/tona-render song.tona --listen /tmp/listen_song

# Hygiene gate + tonal balance & device translation advisories
python3 scripts/analyze_audio.py /tmp/song.wav --device-check --target auto
```

Both tools use the same octave-band method. Bands are measured relative to 1 kHz, and pink noise reads 0 dB in every band.

- `scripts/tonal_balance.py` measures the loudest 30 s; `scripts/device_translation.py` measures device crest and harshness on the loudest 8 s (`TRANSLATION_WINDOW_SECONDS = 8.0`) so quiet intros and breakdowns never inflate crest.
- The Rust analyzer (`crates/tonalang/src/analysis/tonal/mod.rs`) measures windows spread over the whole file.

| Readout            | Meaning                                                                                                                                           |
| :----------------- | :------------------------------------------------------------------------------------------------------------------------------------------------ |
| `HF slope`         | Least-squares slope of the 1, 2, 4 and 8 kHz bands in dB/oct. Balanced modern mixes land around -1 to -4.                                         |
| `low-mid excess`   | Mean of 250/500 Hz minus mean of 1/2 kHz. High values read as mud or boxiness.                                                                    |
| `air`              | 16 kHz band vs 1 kHz. Very low values read as dull or "behind a blanket".                                                                         |
| `width`            | Side/mid RMS ratio.                                                                                                                               |
| `R-L`              | Right minus Left RMS balance in dB (`<= +/-1.5 dB` for `auto`/`streaming`/`club`/`mobile`).                                                       |
| `crest` per device | Peak-to-RMS on the loudest 8 s through a simulated laptop (180 Hz HPF) or phone (250 Hz HPF). High crest means small speakers hear mostly clicks. |

The Rust verdict separates the two kinds of result:

- `PASSED (Studio Grade)`: hygiene and tonal gates both pass.
- `PASSED (technical) - TONAL BALANCE ISSUES`: the render is clean but the mix is off.
- `ATTENTION REQUIRED`: a hygiene check failed.

In `scripts/analyze_audio.py`, only hard technical faults (`empty`, `silent`, `clipping`, `true_peak`, `dc_offset`, `clicks`, `isolated_clicks`, `zipper`, `phase`, `squashed`, `mostly_silent`) populate `defects` and return exit code `1`. `device:` and `tonal:` notes from `--device-check`, and `artifact:` notes, are listed under `advisories` (`ADVISORIES` in console output) and never change the exit code. The translation score is informational, not a pass/fail number.

## 1b. Gain-stage with solo loudness, then ask the critic what it hears

The mute-one `vs rest dB` column in `--listen` tells you what a part _adds_ to the mix; it
under-reports sustained, wide parts (a pad can read `buried -12 dB` while it is the loudest
thing in the room). Every `tona-render --listen <DIR>` report therefore also renders each
sounding part in isolation over its loudest section and prints `solo LUFS | solo corr` right
in the per-section and `## Parts` tables of `<DIR>/listen_report.md` (mirrored in
`listen_report.json`).

Starting points that read as a finished club record (adjust to the genre, not the other
way round): kick -13..-15, mid bass -15..-17, sub -20..-22, chord/stab bed -14..-17, pad
-18..-21, hats -22..-26, clap -19..-21 LUFS. Two red flags that `--listen` surfaces
automatically as warnings:

- **`warning · dominant part`**: a part's `solo LUFS` sits within `1.0 LU` of the section
  mix (it is the mix; everything else is being limited around it), and
- **`warning · mono-unsafe part`**: a pitched part's `solo corr` falls below `+0.30` (wide
  unison + chorus + imager cancels in mono and the part turns into a wobbling, "crazy"
  texture on phones).

Then run the critic on a 30-45 s excerpt of the busiest section, genre first:

```bash
ffmpeg -y -i /tmp/song.wav -ss 44 -t 45 -b:a 192k /tmp/drop.mp3
python3 scripts/listen_critic.py genre /tmp/drop.mp3 --genre "deep house" --reference "classic 1990s US deep house" --trials 3
python3 scripts/listen_critic.py describe /tmp/drop.mp3 --genre "deep house" --trials 3
```

What the critic can and cannot do (calibrated on this engine's renders):

- It hears arrangement, rhythm density, timbre class (plucky vs sustained, bright vs
  dark), vocals vs synth, and obvious clutter. Act on findings that recur in every trial.
- It is nearly deaf below ~150 Hz: a 43 Hz kick or a sine sub reads as "no kick / no
  bass" even when the meters show them leading. Judge the low end with `--solo` loudness,
  the 63/125 Hz bands and `Missing Fundamental Ratio`, never with the critic.
- It describes short, rhythmic chord stabs played by any synthetic timbre as an
  "arpeggiated / plucky lead" and a hard 4:1 sidechain pump on a held chord as an
  "oscillating" line. If it insists on "lead" where you wrote chords, lengthen the
  notes, soften the attack, low-pass harder and ease the pump before touching anything
  else.
- Single-trial scores swing by 3-4 points on identical audio; only medians and recurring
  issues mean anything. `genre` exits 1 until the majority of trials hear the intended
  genre, which makes it a usable gate in a loop.
- **`ab` mode calibration limit:** empirical calibration showed `listen_critic.py ab` is at
  chance on subtle mix/EQ/tone changes and invented audible differences on 3/6 identical-file
  pairs. Always keep `--agreement 1.0` (100% consensus across both play orders), never use
  `ab` to decide fine EQ or gain moves, and rely on `listen_critic.py` only as a coarse
  arrangement/artifact hint backed by `tona-render --listen` and `scripts/analyze_audio.py`.

## 2. Advisory targets

Tonal thresholds (`DeliveryTarget::tonal_thresholds()` in Rust, mirrored by `TONAL_THRESHOLDS` in `scripts/tonal_balance.py`):

| Target               | HF slope (dB/oct) | Max low-mid excess | Min air | Min width | Typical genres (aliases)                                                      |
| :------------------- | :---------------: | :----------------: | :-----: | :-------: | :---------------------------------------------------------------------------- |
| `auto` / `streaming` |   -3.8 .. +1.5    |       6.0 dB       | -20 dB  |   0.25    | `pop synthpop citypop jazz rock folk acoustic classical vocal schlager`       |
| `club`               |   -3.8 .. +1.5    |       6.5 dB       | -20 dB  |   0.15    | `techno trance dnb breakbeat dubstep trap synthwave outrun disco edm electro` |
| `mobile`             |   -4.5 .. +1.0    |       5.0 dB       | -30 dB  |   0.15    | phone-speaker / mono-first checks                                             |
| `deep_house`         |   -5.5 .. +1.5    |       7.5 dB       | -24 dB  |   0.15    | `house progressive_house microhouse`                                          |
| `boom_bap`           |   -5.5 .. +1.5    |       7.0 dB       | -28 dB  |   0.15    | `hip_hop hiphop boombap`                                                      |
| `dub_techno`         |   -6.0 .. +1.5    |       8.0 dB       | -28 dB  |   0.20    | `dub`                                                                         |
| `lofi`               |   -6.5 .. +1.0    |       8.0 dB       | -32 dB  |   0.15    | `lo_fi chillhop vaporwave chiptune tape`                                      |
| `ambient`            |   -7.0 .. +1.5    |       8.0 dB       | -34 dB  |   0.30    | `cinematic soundtrack soundscape drone orchestral space wide`                 |

Loudness/true-peak guidance is separate from the tonal gate: streaming -11.5 to -16 LUFS at <= -1.0 dBTP, club -8 to -11 LUFS at <= -0.5 dBTP, mobile -11 to -14 LUFS at <= -1.0 dBTP, ambient -18 to -26 LUFS at <= -1.5 dBTP; L/R imbalance stays under 1.5 dB (2.0 dB for ambient).

Laptop and phone crest on the loudest 8-second window (`MAX_SMALL_SPEAKER_CREST_DB = 18.0` in `scripts/device_translation.py`) and the tonal targets above are advisory reference ranges. Judge them alongside `tona-render --listen` rather than flattening macro-dynamics or carving narrow notches to chase a score.

Declare the song's intended profile once in the script with `mastering: #<target-or-alias>` (for example `mastering: #vaporwave`, `mastering: #techno`, `mastering: #cinematic`): `tona-render --analyze`, `--compare-reference`, and `tona-measure` then grade against that profile, and `tona-render --target <TARGET>` / `scripts/analyze_audio.py --target <TARGET>` override it for one run. Intentionally dark genres (dub techno, lo-fi, vaporwave, chiptune) should declare their own target rather than `#ambient` or a loosened default; an explicit `master = MasterBus(preset: ...)` always wins over any character the directive would imply.

## 3. Diagnose and correct

Fix the source first. A master EQ can tilt the whole mix, but it cannot un-mask two parts fighting in the same band.

| Symptom (readout)                     | Likely cause                                                                                            | Correction (in this order)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| :------------------------------------ | :------------------------------------------------------------------------------------------------------ | :----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `dull` (slope below the minimum)      | Synth `cutoff` values below ~2 kHz, bus `LowPass` at 5-8 kHz, dark reverbs (`damping` above 0.35)       | Raise synth cutoffs and bus lowpasses to 10-13 kHz. Open hat/snare filters and add hat/snare top (`tone`, a high shelf around 7 kHz). Then use a master high shelf (+2 to +3 dB at 10 kHz).                                                                                                                                                                                                                                                                                                                              |
| `no_air` (16 kHz too low)             | Everything is lowpassed below 10 kHz                                                                    | Hat `LowPass` at 12-14 kHz with the hat HPF at 2-3 kHz, plus the pad/lead EQ high shelf. The master shelf comes last.                                                                                                                                                                                                                                                                                                                                                                                                    |
| `harsh` (slope above the maximum)     | Resonant leads, too many hats, a 2-5 kHz boost                                                          | Lower lead `res` and `filter_env_amount`. Cut 2.5-4 kHz on the lead bus and turn the hats down.                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `muddy` (low-mid excess)              | Pads and bass overlapping at 200-500 Hz, reverb on low parts                                            | Raise bus HPFs (pads 150 Hz, leads 160 Hz). Cut 280-380 Hz on the pad, bass and lead EQs. Keep the master cut gentle (-1.5 to -2 dB at 300 Hz, Q ~0.9). Do **not** boost 250 Hz on the master.                                                                                                                                                                                                                                                                                                                           |
| `narrow` (width low)                  | Mono synths and no chorus                                                                               | Chorus on the pads/leads (`mix` 0.35-0.5), reverb `width: 1.0`, `StereoImager` width 1.2-1.4 with `freq_width` about 0.5. Keep everything below 120 Hz mono (`MonoMaker`).                                                                                                                                                                                                                                                                                                                                               |
| `lr_imbalance` (abs(R-L) > 1.5 dB)    | Polyphonic chord arrays scheduled on monophonic synths, or `Synth` random `spread` on mono leads        | Schedule chord progressions (`[Dm9:1bar  Bbmaj7:1bar]`) on polyphonic tracks (`PolySynth`, `Saw`, `Pulse`) and set `spread: 0` on monophonic bass/lead `Synth` nodes.                                                                                                                                                                                                                                                                                                                                                    |
| `device: PEAKY TRANSIENTS` (advisory) | Hits stand far above the sustained sound in the loudest 8 s once the lows are removed                   | Listen to the laptop and phone previews (section 6) first; deliberate punch can be right. If the hits really jump out, isolate the culprit with `tona-render --stems <DIR>` (spiky percussive guitar/pluck chops often beat the snare) and fix it at the source: softer attack (`~5ms`), fast track compression, gentle drum-bus compression, or more level on sustained mid-range parts (lead, chords). Do not notch the simulated 2.6 / 3.2 kHz speaker resonances or flatten the arrangement just to move the number. |
| `device: TINNY / HARSH`               | Too much 2.5-4.5 kHz                                                                                    | Cut on the lead/pad buses, not on the drums first.                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `device: SEVERE LEVEL DROP`           | The energy sits almost entirely below 180 Hz                                                            | Add harmonics to the bass (saw/pulse layer, drive, a 100-300 Hz body).                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| Mono loss high                        | Out-of-phase stereo tricks                                                                              | Lower the Haas/chorus depth on the bass and leads, and keep the sub mono.                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| LUFS low                              | Mix level below target with `loudness_off: 1`                                                           | Raise `MasterBus` `comp_makeup:` (dB) or adjust `loudness_target:` in 1 dB steps while keeping limiter load under 3 dB and true peak at or below -1.0 dBTP.                                                                                                                                                                                                                                                                                                                                                              |
| Clicks / discontinuities              | White-noise hats stacked on the same 16ths, or resonant filters automated while an LFO also drives them | Interlock the hats across 16ths. Never automate a parameter that an `Lfo` is also driving; put the automation on a separate `LowPass` node.                                                                                                                                                                                                                                                                                                                                                                              |

## 4. Physical background

- **Mono fold-down:** many phone and social-media plays are summed to mono. Keep bass and the lead centred, and put width in pads and FX above ~300 Hz.
- **Missing fundamental:** laptops roll off below ~180 Hz and phones below ~250 Hz, so a sine sub alone disappears on them. Energy at 100-350 Hz (harmonics of the bass) lets the ear reconstruct the fundamental. The analyzer reports this as `Missing Fundamental Ratio`, with a target of at least 0.35 for bass music.
- **Elliptical EQ layout:** 20-120 Hz mono, 120-400 Hz mostly centred, 400 Hz-3 kHz a centred core with some side, 3-20 kHz free stereo.

## 5. Master bus template

This is a starting point, not a recipe. Every value is adjusted from the measurements in section 1.

```tona
master_mono = MonoMaker(crossover: 120hz, mono_amount: 1)
master_eq = Eq(
    low_freq: 55hz,
    low: 0db,
    peak1_freq: 320hz,
    peak1_gain: -1.5db,
    peak1_q: 0.9,
    peak2_freq: 3.5khz,
    peak2_gain: 0db,
    peak2_q: 0.9,
    high_freq: 10khz,
    high: 0db,
)
master_imager = StereoImager(width: 1.25, haas_ms: 0ms, freq_width: 0.5)
master        = MasterBus(preset: #transparent, limiter_ceiling: -1.2db)

mix_bus -> master_mono -> master_eq -> master_imager
```

`out` feeds the engine `MasterBus` directly. Use a single mastering stage: declare `master = MasterBus(preset: #transparent, ...)` for flat EQ, uncoloured bus glue, and true-peak limiting, and avoid placing custom `Limiter` or `TruePeakMaximizer` stages upstream (`W012`/`W015`). Keep measured limiter load below 3.0 dB (`tona-render --analyze`).

## 6. Device previews for the user

Generate these simulated device previews for `scripts/listen_critic.py` and for the user to listen to (keep raw `.wav` blobs out of text-only main agent context):

```bash
python3 scripts/analyze_audio.py song.wav --simulate-device laptop --sim-out /tmp/laptop.wav
python3 scripts/analyze_audio.py song.wav --simulate-device phone --sim-out /tmp/phone.wav
python3 scripts/analyze_audio.py song.wav --simulate-device mono --sim-out /tmp/mono.wav
```
