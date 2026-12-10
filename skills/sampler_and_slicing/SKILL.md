---
name: sampler_and_slicing
description: Work with PCM audio samples, transient slice chopping, pitch shifting, timeline Audio() warping, resampling, and multi-sample kits in Tona. Use when loading WAV/FLAC/OGG/MP3 samples, slicing breaks with Sample().slice(N), or time-stretching linear audio clips. Don't use for synthesized Drum circuits (use drum_programming) or synthesizer oscillator design (use sound_design).
---

# Sampler & Audio Slicing Architecture

This skill covers working with PCM audio samples and timeline audio tracks in Tona (`SPEC.md` §14): `Sample(...)`, `.slice(...)`, per-step parameter locks, `Audio(warp: ...)` / `Warp(...)` time-stretching, `resample(...)`, and multi-sample drum kits.

---

## 1. Loading & Playing Samples (`Sample`)

`Sample("path", ...)` is the canonical sampler constructor (`SPEC.md` §14.1), resolving project `audio/` paths, bundled assets, and `@pack/...` library packs:

```tona
// Load sample from asset library and trigger playback:

vocal = Sample("vocal_chop_1.wav")

#intro 2bars {
    vocal [0:4beats@0.85 _:4beats]
}

song {
    #intro
}
```

---

## 2. Slice Chopping Workflows

### 1. Equal-Division & Transient Chopping (`.slice(...)`)

`.slice(n)` partitions an audio loop into `n` equal segments, `.slice(#transients)` cuts on detected transients, and `.slice([times])` cuts at explicit offsets:

```tona
// Slice a drum break into 16 equal slices with monophonic choke:

breakbeat = Sample("drum_break_120bpm.wav").slice(16, choke: true)

#drop 4bars {
    breakbeat [0 1 4 3  0 0 4 15  0 1 4 3  0 0 6.rev 7]
}

song {
    #drop
}
```

### 2. Windowed Sample Playback (`start:`, `end:`)

Trim a sample region using explicit time offsets:

```tona
chop = Sample("vocal_phrase.wav", start: 1.25s, end: 1.75s, attack: 3ms, release: 8ms)

#verse 2bars {
    chop [0@0.9 _ _ _  _ _ _ _  0@0.75 _ _ _  _ _ _ _]
}

song {
    #verse
}
```

---

## 3. Slice Articulation, Envelopes & `resample(...)`

Shape sample playback with envelopes and per-step parameter locks (`pitch`, `reverse`, `cutoff`, `pan`), or bounce any track into a sliced sampler with `Sample(resample(lead, dur: 1bar, slices: 16))` (`SPEC.md` §14.3):

```tona
sample_hit = Sample("stab.wav", attack: 8ms, release: 120ms, pan: -0.35)

#hits 1bar {
    sample_hit [0(pitch: +2semitones) _ _ _  0(cutoff: 1.8khz) _ _ _  _ _ _ _  _ _ _ _]
}

song {
    #hits
}
```

---

## 4. Time-Stretching (`Audio(warp:)` & `Warp`)

Timeline audio clips stretch automatically via `Audio(warp: #beats | #complex | #complex_pro | #off)` (`SPEC.md` §14.2). For standalone real-time node stretching, route through `Warp`:

```tona
audio_loop = Sample("guitar_riff_110bpm.wav")
warper     = Warp(speed: 1.16, pitch: 0, grain_size: 40ms)

audio_loop -> warper
```

---

## 5. Building Multi-Sample Drum Kits

Combine discrete one-shot samples into a shared drum bus:

```tona
k1 = Sample("kick_punch.wav", attack: 2ms, release: 10ms)
s1 = Sample("snare_acoustic.wav", attack: 2ms, release: 12ms)
h1 = Sample("hat_closed.wav", attack: 2ms, release: 8ms)
c1 = Sample("clap_stereo.wav", attack: 2ms, release: 12ms)
drums = Bus(k1, s1, h1, c1)
    .compress(ratio: 3, thresh: -14db)

#beat 4bars {
    k1.four()
    s1.backbeat()
    h1 [0 _ 0 _  0 _ 0 _  0 _ 0 _  0 _ 0 _]
    c1 [_ _ _ _  0@0.7 _ _ _  _ _ _ _  0@0.7 _ _ _]
}

song {
    #beat
}
```

---

## 6. Zero-Crossing Snapping & Click Prevention

1. **Apply Short Attack & Release Fades**:
   Slicing non-zero waveforms creates step discontinuities. Set `attack: 2ms` and `release: 5ms` on chopped samples unless slices already begin and end at zero crossings.
2. **Use Native Sample Rates**:
   Provide 44.1 kHz or 48 kHz WAV assets where possible; the engine resamples other rates automatically.
