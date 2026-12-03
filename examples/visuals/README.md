# Audio-Reactive GPU Visuals (`examples/visuals/`)

22 standalone audio-reactive GPU shader showcases plus the shared `viz_library.tona` preset library. Each `.tona` file pairs a short synth/drum loop with a `VideoOut` stage driven by live audio envelopes, spectrum bins, or custom 2D/3D SDF shader functions compiled to WebGPU (WGSL).

## Rendering Audio + Video

```sh
# Export MP4 video + audio at 1280x720 @ 60 FPS
cargo run --release -p tonalang --bin tona-render -- examples/visuals/18_user_codable_tona_shader.tona --video /tmp/shader18.mp4

# Render audio only and run mastering/artifact checks
cargo run --release -p tonalang --bin tona-render -- examples/visuals/01_cyberpunk_outrun_core.tona -o /tmp/vis01.wav --analyze
```

## Shared Preset Module

| File                                     | Tona Features Demonstrated                                                                                                                                 |
| :--------------------------------------- | :--------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [`viz_library.tona`](./viz_library.tona) | Reusable `VideoOut` stage presets (`VizOutrunCanyon`, `VizSolarEclipse`, `VizMinimalSpline`, `VizUserHyperGyro`, etc.) and Nyquist-tamed drum/bass presets |

## Visual Showcases

| File                                                                                 | Genre / Style         | BPM | Key / Scale | Tona / Shader Features Demonstrated                                                                              |
| :----------------------------------------------------------------------------------- | :-------------------- | :-: | :---------- | :--------------------------------------------------------------------------------------------------------------- |
| [`01_cyberpunk_outrun_core.tona`](./01_cyberpunk_outrun_core.tona)                   | Nightdrive Synthwave  | 124 | A2 minor    | Built-in `#cyberpunk_spectrum` scene with kick-envelope bloom modulation                                         |
| [`02_studio_mastering_analyzer.tona`](./02_studio_mastering_analyzer.tona)           | Progressive Electro   | 128 | F2 minor    | `#studio_meters` 64-bin spectrum waterfall, LUFS meter, and stereo vectorscope                                   |
| [`03_vector_crt_lissajous.tona`](./03_vector_crt_lissajous.tona)                     | Analog Electro        | 120 | C3 dorian   | `#lissajous_oscilloscope` emerald phosphor X-Y stereo phase trace                                                |
| [`04_hyperbolic_neon_tunnel.tona`](./04_hyperbolic_neon_tunnel.tona)                 | Driving Techno        | 138 | E2 minor    | `#neon_tunnel` hyperbolic warp tunnel with beat-reactive camera speed                                            |
| [`05_kleinian_fractal_mandala.tona`](./05_kleinian_fractal_mandala.tona)             | Psychedelic Techno    | 126 | D2 phrygian | `#fractal_mandala` raymarched Kleinian symmetry with polar kaleidoscope                                          |
| [`06_volumetric_plasma_aurora.tona`](./06_volumetric_plasma_aurora.tona)             | Cosmic Synth          | 118 | G2 lydian   | `#plasma_aurora` volumetric FBM nebula and audio-reactive ferrofluid core                                        |
| [`07_polar_radial_harmonics.tona`](./07_polar_radial_harmonics.tona)                 | Melodic Techno        | 130 | F#2 minor   | `#radial_harmonics` 360-degree polar spectrum ring and bass shockwaves                                           |
| [`08_chladni_cymatics_resonator.tona`](./08_chladni_cymatics_resonator.tona)         | Modal Electronica     | 122 | B2 minor    | `#chladni_cymatics` standing-wave nodal plate patterns driven by harmonic centroid                               |
| [`09_synthwave_canyon_odyssey.tona`](./09_synthwave_canyon_odyssey.tona)             | Midtempo Synthwave    | 92  | A2 minor    | `#synthwave_canyon` wireframe terrain, sun grid, and continuous `scene.morph`                                    |
| [`10_voronoi_bioluminescent_reef.tona`](./10_voronoi_bioluminescent_reef.tona)       | Aquatic Downtempo     | 90  | D2 dorian   | `#voronoi_caustics` cellular caustics with `#arctic_ice` color grading                                           |
| [`11_quantum_attractor_orbitals.tona`](./11_quantum_attractor_orbitals.tona)         | IDM / Electronica     | 96  | F#2 minor   | `#quantum_attractor` strange-attractor particle orbitals under `#ultraviolet` theme                              |
| [`12_blackhole_event_horizon.tona`](./12_blackhole_event_horizon.tona)               | Dark Space Ambient    | 88  | C2 minor    | `#blackhole_gravitational` gravitational lensing and relativistic accretion disk                                 |
| [`13_modular_director_showcase.tona`](./13_modular_director_showcase.tona)           | Cinematic Electronica | 94  | C2 minor    | Multi-scene timeline transitions (`#portal`, `#vortex`, `#shockwave`, `#luma_burn`) importing `viz_library.tona` |
| [`14_cyber_city_neon_rain.tona`](./14_cyber_city_neon_rain.tona)                     | Cyberpunk Chill       | 90  | C#2 minor   | `#cyber_city_rain` procedural skyline and wet-pavement reflections                                               |
| [`15_amethyst_crystal_cavern.tona`](./15_amethyst_crystal_cavern.tona)               | Crystalline Ambient   | 88  | E2 dorian   | `#crystal_cavern` refractive octahedral crystal geode raymarching                                                |
| [`16_total_solar_eclipse_corona.tona`](./16_total_solar_eclipse_corona.tona)         | Orbital Downtempo     | 92  | D2 minor    | `#solar_eclipse` diamond-ring flare and magnetic coronal streamers                                               |
| [`17_sacred_lotus_zen_garden.tona`](./17_sacred_lotus_zen_garden.tona)               | Zen Chill             | 86  | F2 major    | `#lotus_zen_garden` golden-ratio petals over acoustic water ripples                                              |
| [`18_user_codable_tona_shader.tona`](./18_user_codable_tona_shader.tona)             | Custom WGSL Showcase  | 118 | F2 minor    | Custom Tona 2D skybox `fn(p, t)` + 3D gyroid/octahedron SDF `fn(pos, t)` compiled to WGSL                        |
| [`19_celestial_magnetosphere_cosmos.tona`](./19_celestial_magnetosphere_cosmos.tona) | Luminous Synth-Pop    | 116 | Eb2 major   | `#celestial_magnetosphere` beat-synced silk ribbons and orbiting bokeh particles                                 |
| [`20_minimal_black_spline_curve.tona`](./20_minimal_black_spline_curve.tona)         | Minimal Techno        | 112 | D2 dorian   | `#minimal_spline` single anti-aliased waveform spline on a pure black canvas                                     |
| [`21_minimal_pulsar_ridgelines.tona`](./21_minimal_pulsar_ridgelines.tona)           | Pulsar Electronica    | 116 | D2 minor    | Custom 2D shader using `fold` + `curve_dist` to draw stacked pulsar ridgelines                                   |
| [`22_minimal_eclipse_ring_scope.tona`](./22_minimal_eclipse_ring_scope.tona)         | Polar Scope Techno    | 110 | E2 minor    | Custom polar SDF ring with live `wave()` / `spectrum()` deformation and orbiting phase marker                    |
