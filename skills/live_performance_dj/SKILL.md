---
name: live_performance_dj
description: Live scene launching, section morphing, console commands, DjDeck/DjMixer/DjFilter modules, live looping, and glitch-free hot-reload in Tona. Use when authoring live { } blocks, DJ deck transitions, loopers, or live-coding workflows. Don't use for offline linear song arrangement (use tona_composition), sample slicing (use sampler_and_slicing), or final mastering (use audio_mastering).
---

# Live Performance, Scene Launching & DJ Modules

This skill covers declarative scene launching (`live { }`), interactive live commands (`SPEC.md` §16), DJ deck/mixer/filter DSP modules, and glitch-free live-coding hot-reload in `tonalang` (`crates/tonalang/src/runtime/`), `tonband` (`crates/tonband/src/modules/`), and `tona/`.

---

## 1. Scene Grid & The `live { }` Block (`SPEC.md` §16.1)

Every `#section` doubles as a launchable scene in the studio Live view (`tona/` session clip launcher, backed by `crates/tonalang/src/runtime/live_control/`). Rows are sections, columns are tracks, and each cell is that track's part. The `live { }` block configures launch quantization and automatic follow actions:

```tona
// Liquid Drum & Bass live scene set (174 BPM, D minor)

use "stdlib/drums/kits.tona"
use "stdlib/fx/tone_shapers.tona"
use "stdlib/instruments/bass.tona"
use "stdlib/instruments/pads.tona"

bpm: 174
root: D2
scale: #minor
harmony [i:1bar bVI:1bar bVII:1bar iv:1bar]
kit: #studio_kit

hat_c = hat_c.chorus(0.6hz, depth: 0.35, mix: 0.32).width(1.3)

bass = Reese(cutoff: 1.4khz, gain: 0.52)
    .bass_punch_strip()
    .dj_filter(0.5)
    .mono_maker(120hz)
pad = GlassPad(cutoff: 14khz, gain: 0.72)
    .hpf(420hz)
    .eq(peak1_freq: 360hz, peak1_gain: -4.5db, peak1_q: 1)
    .width(1.32)
stab = PolySynth(
    voices: 6,
    waveform: #saw,
    waveform_secondary: #triangle,
    osc_mix: 0.35,
    unison: 0.65,
    detune: 0.12,
    spread: 0.62,
    filter_type: #ladder24,
    cutoff: 4.8khz,
    res: 0.22,
    attack: 6ms,
    decay: 360ms,
    sustain: 0.45,
    release: 260ms,
    gain: 0.95,
)
    .hpf(380hz)
    .delay(time: 3/16, feedback: 0.3, mix: 0.24)
    .reverb(#plate, decay: 1.5s, mix: 0.22)
    .width(1.22)
drums = Bus(kick, snare, hat_c, hat_o)
    .drum_bus_glue()
master = MasterBus(preset: #transparent, limiter_ceiling: -1.2db)

kick.duck(bass, pad, amount: 0.48, release: 55ms)

mix {
    drums   0.5db
    bass    -1db
    pad     -2db    pan: -0.38
    stab    3.5db   pan: 0.38
}

#intro 4bars {
    hat_c [x o x o  x o x o  x o x o  x o x o]
    pad   harmony
    stab  [Dm9:1bar _:1bar C:1bar _:1bar]
}

#build 4bars {
    kick  [X _ _ _  _ _ _ _  _ _ X _  _ _ _ _]
    hat_c [x o x o  x o x o  x o x o  x o x o]
    pad   harmony
    stab  [Dm9:1bar _:1bar C:1bar _:1bar]
    bass.follow(harmony, [1@0.9 ~ ~ ~  _ _ 5@0.76 ~  1@0.86 ~ ~ ~  _ _ 7@0.74 _])
    bass.dj_filter.filter_color 0.22 -> 0.5 over 4bars
    last(1bar) {
        snare.roll(16, dur: 1bar).vel(0.24 -> 0.78)
    }
}

#drop 8bars, morph: 2bars, morph_curve: #smooth {
    harmony [i:1bar bVI:1bar bVII:1bar iv:1bar] * 2
    kick    [X _ _ _  _ _ _ _  _ _ X _  _ _ _ _]
    snare   [_ _ _ _  X _ _ _  _ _ _ _  X _ _ o]
    hat_c   [x o x o  x o X o  x o x o  x o X o]
    hat_o   [_ _ x _  _ _ _ _  _ _ x _  _ _ _ _]
    pad     harmony
    stab    harmony
    bass.follow(harmony, [1@0.94 ~ _ 1@0.76  _ _ 5@0.82 _  7@0.78 ~ _ 5@0.74  _ _ 1@0.86 _])
}

#outro 4bars {
    hat_c [_ _ o _  _ _ o _  _ _ o _  _ _ _ _]
    pad   harmony
}

live {
    launch: 1bar
    #intro   then #build
    #build   x2 then #drop
    #drop    x4 then #outro
    #outro   then stop
}
```

- **`launch:`**: Quantizes scene launches and jumps (`1bar` default, `4bars`, `1beat`, or `0` for immediate launch).
- **Follow actions**: `then #section`, `then next` (next section in file order), `then stop`, or `then back` (return to the `song { }` timeline). `xN` repeats the scene `N` times before following. Scenes without a `live` row loop until another launch occurs.
- **Section morphing (`SPEC.md` §12)**: `morph: 2bars` (with optional `morph_curve: #smooth` or `#lin`) blends tempo, crossfades tracks exclusive to either section, switches shared tracks on the midpoint bar, and glides automated parameters.

---

## 2. Live Console Commands & Performance Recording (`SPEC.md` §16.2–16.3)

Live commands run in the live console or bind to pads, keys, and MIDI controllers (they are runtime actions, never written inside `.tona` files). Add `now` to bypass `launch:` quantization:

| Command                                             | Action                                                                   |
| :-------------------------------------------------- | :----------------------------------------------------------------------- |
| `play #drop`                                        | Launch `#drop` across all tracks at the next launch point                |
| `play bass #drop`                                   | Launch only `bass`'s part from `#drop`; other tracks keep playing        |
| `play #drop morph: 4bars`                           | Morph smoothly into `#drop` over 4 bars                                  |
| `stop` / `stop bass`                                | Stop all tracks or a single track                                        |
| `go 49` / `go 17.3` / `go #drop` / `go "Main drop"` | Jump to a 1-based `bar`/`bar.beat`, section row, or `song` marker        |
| `loop #drop` / `loop 49..57` / `loop off`           | Engage or clear a live transport loop without modifying the `.tona` file |
| `back`                                              | Return all tracks to the `song { }` arrangement timeline                 |
| `bass.cutoff -> 3khz over 2bars` / `bpm = 132`      | Ramp or set any track parameter, macro (`energy = 0.8`), or `bpm` live   |
| `record` / `record off`                             | Capture scene/part launches and thinned knob gestures into `song { }`    |

Note that channel `solo` is also live session state (auditioned via the runtime cue/solo controls, never written into `mix { }` per `SPEC.md` §10).

---

## 3. Bipolar DJ Filter, `DjDeck`, `DjMixer` & `Looper` Modules

`crates/tonband/src/modules/` exposes dedicated performance DSP nodes (`docs/modules/{dj_deck,dj_mixer,dj_filter,live_looper}.md`):

- **`.dj_filter` (`DjFilter`, `modules/dj_filter.rs`)**: Single-knob bipolar filter controlled by `filter_color` (`0..1`):
  - `0.5`: Flat neutral bypass.
  - `0.0 .. < 0.5`: Resonant low-pass sweep darkening the signal for submerged intros and breakdowns.
  - `> 0.5 .. 1.0`: Resonant high-pass sweep stripping low end during build-ups and transitions.
- **`DjDeck` (`modules/dj_deck.rs`)**: Streaming 60-second stereo ring-buffer deck with `speed` (`-2..2`), `play`, `slip_mode` (keeps the underlying timeline advancing during loops/scratches), inertia-smoothed vinyl scratch (`scratch_active`, `scratch_delta`), sample-indexed loop roll (`loop_active`, `loop_start`, `loop_length`), turntable `spin_up_duration` / `brake_duration`, and beat-phase sync (`sync_phase_active`, `target_downbeat`, `current_downbeat`, `time_stretch_ratio`).
- **`DjMixer` (`modules/dj_mixer.rs`)**: Dual-deck crossfader bus (`deck_a`, `deck_b`) with smoothed `crossfader` (`0` = Deck A, `0.5` = center, `1` = Deck B), selectable `curve` (`#linear`, `#constant_power` / `#equal_power`, `#cut` / `#scratch`), and `master_volume` (`0..2`).
- **Performance Macros (`SPEC.md` §11) & `Looper` (`SPEC.md` §14.3)**: Bind multiple filter/EQ/FX moves to a single knob with `macro energy = 0.5 { bass.cutoff: 300hz..3.5khz, snare.reverb.mix: 0.15..0.5 }`, grab live audio with `Looper(bars: 2)`, or trigger inline fills with `.stutter(1/16, dur: 2beats)` and `.tape_stop(dur: 1beat)`.

```tona
// Three-band EQ cut and bipolar DJ filter sweep on a bus:

drums = Bus(kick, snare, hats).eq(low: 0db, mid: 0db, high: 0db).dj_filter(0.5)

#breakdown 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hats [x o x o  x o x o  x o x o  x o x o]
    drums.eq.low = -18db
    drums.dj_filter.filter_color 0.5 -> 0.82 over 4bars
}
```

---

## 4. Glitch-Free Live-Coding Hot-Reload (`SPEC.md` §20.1)

When editing `.tona` source while `AudioRuntime` (`crates/tonalang/src/runtime/mod.rs`) is playing:

1. **Last-Known-Good Resilience**: If the edited buffer emits any `SEVERITY_ERROR` diagnostic, the audio and video engines keep playing the previous valid compiled graph without interruption while the editor highlights the exact offending byte span.
2. **Bar-Quantized Graph Swap**: Once the buffer compiles cleanly (`0` errors), `hot_reload_quantized` swaps the new schedule and graph on the next beat/bar boundary while preserving active delay/reverb tails and voice state across matching track IDs.
3. **Smoothed Parameter Transitions**: Parameter mutations (`GraphParameterSmoother`) interpolate across block boundaries to prevent zipper noise and clicks.
