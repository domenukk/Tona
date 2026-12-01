# VideoOut Module

The `VideoOut` module extracts real-time multi-stem audio features, 64-bin log-spaced FFT spectra, stereo Lissajous/oscilloscope waveforms, and sample-accurate shader modulations on the audio thread and streams [`VisualFrameUniforms`] packets over a lock-free SPSC ring buffer to the GPU compute video renderer.

## Description

`VideoOut` acts as both a zero-latency stereo passthrough tap and a multi-stem visual sink (`NodeSubsystemRole::VideoSink`). When `RenderSubsystemMask::VIDEO_OUT` is disabled (such as during headless `.wav` bounces), the audio engine automatically bypasses `VideoOut` in $O(1)$ time and prunes any upstream modulation branches that exclusively feed it.

## Inputs

- **`in`**: Master stereo audio input for visualization and passthrough.
- **`stem_kick`**: Kick drum stem feature tap.
- **`stem_snare`**: Snare/clap stem feature tap.
- **`stem_hat`**: Hi-hat/cymbal stem feature tap.
- **`stem_bass`**: Sub/mid bass stem feature tap.
- **`stem_lead`**: Lead synth stem feature tap.
- **`stem_pad`**: Pad/chord bed stem feature tap.
- **`stem_vocal`**: Vocal/formant stem feature tap.
- **`stem_fx`**: Riser/impact FX stem feature tap.
- **`fps`**: Target video frame rate.
- **`width`**: Target video width in pixels.
- **`height`**: Target video height in pixels.
- **`bloom`**: HDR Kawase bloom intensity.
- **`kaleidoscope`**: Kaleidoscope mirror symmetry fold count.
- **`reactivity`**: Global audio-reactivity modulation depth.
- **`palette`**: Color palette and scene preset index.
- **`camera_shake`**: Kick/sub-driven camera impulse shake.
- **`zoom`**: Scene camera zoom factor.
- **`rotation`**: Scene camera roll rotation in radians.
- **`spectrum_mode`**: Modular spectrum analyzer overlay mode.
- **`scope_mode`**: Modular oscilloscope and Lissajous overlay mode.
- **`color_theme`**: Modular color grading theme override.
- **`hue_shift`**: Continuous perceptual hue rotation offset.
- **`aberration`**: Radial lens chromatic aberration intensity.
- **`vignette`**: Cinema anamorphic vignette and scanline depth.
- **`mirror_mode`**: Domain symmetry folding mode.
- **`speed`**: Scene time-warp animation speed multiplier.
- **`contrast`**: Filmic S-curve contrast and saturation boost.
- **`strobe`**: Beat-locked transient flash intensity.
- **`morph`**: Intra-scene 3D geometry and topology morph factor.
- **`target_scene`**: Target scene preset index for seamless morph transitions.
- **`scene_mix`**: Inter-scene morph and blend progress between palette and target_scene.
- **`transition_mode`**: Spatial and HDR scene transition morph style.

## Outputs

- **`out`**: Zero-latency stereo audio passthrough.

## Parameters

- **`fps`**: Target video frame rate (`1.0` to `240.0`, default `60.0`).
- **`width`**: Target video width in pixels (`16.0` to `7680.0`, default `1920.0`).
- **`height`**: Target video height in pixels (`16.0` to `4320.0`, default `1080.0`).
- **`bloom`**: HDR Kawase bloom intensity (`0.0` to `2.0`, default `0.85`).
- **`kaleidoscope`**: Kaleidoscope mirror symmetry fold count (`1.0` to `24.0`, default `1.0`).
- **`reactivity`**: Global audio-reactivity modulation depth (`0.0` to `4.0`, default `1.0`).
- **`palette`**: Color palette and scene preset index (`0.0` to `32.0`, default `0.0`).
- **`camera_shake`**: Kick/sub-driven camera impulse shake (`0.0` to `2.0`, default `0.25`).
- **`zoom`**: Scene camera zoom factor (`0.1` to `10.0`, default `1.0`).
- **`rotation`**: Scene camera roll rotation in radians (`-6.2831855` to `6.2831855`, default `0.0`).
- **`spectrum_mode`**: Modular spectrum analyzer overlay mode (`0.0` to `16.0`, default `0.0`: `0=#auto`, `1=#off`, `2=#horizon_bars`, `3=#studio_analyzer`, `4=#top_hud`, `5=#mirror_eq`, `6=#bottom_flame`).
- **`scope_mode`**: Modular oscilloscope and Lissajous overlay mode (`0.0` to `16.0`, default `0.0`: `0=#auto`, `1=#off`, `2=#split_hud`, `3=#full_lissajous`, `4=#portal_octagon`, `5=#circular_halo`, `6=#ribbon_3d`).
- **`color_theme`**: Modular color grading theme override (`0.0` to `16.0`, default `0.0`: `0=#auto`, `1=#cyberpunk`, `2=#emerald_crt`, `3=#solar_gold`, `4=#arctic_ice`, `5=#ultraviolet`, `6=#monochrome`, `7=#infrared`).
- **`hue_shift`**: Continuous perceptual hue rotation offset (`-1.0` to `1.0`, default `0.0`).
- **`aberration`**: Radial lens chromatic aberration intensity (`0.0` to `2.0`, default `0.35`).
- **`vignette`**: Cinema anamorphic vignette and scanline depth (`0.0` to `2.0`, default `0.50`).
- **`mirror_mode`**: Domain symmetry folding mode (`0.0` to `4.0`, default `0.0`: `0=#off`, `1=#horizontal`, `2=#vertical`, `3=#quad`, `4=#polar`).
- **`speed`**: Scene time-warp animation speed multiplier (`0.0` to `4.0`, default `1.0`).
- **`contrast`**: Filmic S-curve contrast and saturation boost (`0.5` to `2.5`, default `1.0`).
- **`strobe`**: Beat-locked transient flash intensity (`0.0` to `1.0`, default `0.0`).
- **`morph`**: Intra-scene 3D geometry and topology morph factor (`0.0` to `1.0`, default `0.0`).
- **`target_scene`**: Target scene preset index for seamless morph transitions (`-1.0` to `32.0`, default `-1.0`).
- **`scene_mix`**: Inter-scene morph and blend progress between palette and target_scene (`0.0` to `1.0`, default `0.0`).
- **`transition_mode`**: Spatial and HDR scene transition morph style (`0.0` to `5.0`, default `0.0`: `0=#auto`, `1=#portal`, `2=#crossfade`, `3=#vortex`, `4=#shockwave`, `5=#luma_burn`).
- **`bypass`**: Bypass state (`0.0` or `1.0`, default `0.0`).
