# Tona Examples (`examples/`)

Complete index of standalone `.tona` compositions, multi-file suites, audio-reactive GPU visualizers, Rust crate API examples, and browser / Node.js embedding demos in this repository.

## Quick Commands

```sh
# Render a song to WAV and run loudness, tonal, and artifact analysis
cargo run --release -p tonalang --bin tona-render -- examples/deep_house_sunset.tona -o /tmp/sunset.wav --analyze

# Export per-section listening report, solo loudness table, and spectrum charts
cargo run --release -p tonalang --bin tona-render -- examples/deep_house_sunset.tona --listen /tmp/listen_sunset

# Render an audio-reactive GPU shader showcase to MP4 (1280x720 @ 60 FPS)
cargo run --release -p tonalang --bin tona-render -- examples/visuals/18_user_codable_tona_shader.tona --video /tmp/shader18.mp4

# Check canonical Tona formatting
cargo run --release -p tonalang --bin tona-fmt -- --check examples/*.tona
```

---

## 1. Top-Level Compositions (`examples/*.tona`)

### Electronic & Club

| File                                                                                 | Genre / Style          | BPM | Key / Scale  | Tona Features Demonstrated                                                                                                                |
| :----------------------------------------------------------------------------------- | :--------------------- | :-: | :----------- | :---------------------------------------------------------------------------------------------------------------------------------------- |
| [`avicii_silhouette_horizon.tona`](./avicii_silhouette_horizon.tona)                 | Progressive House      | 128 | F#3 minor    | Piano stabs, layered unison supersaw hooks, snare builds, and sidechain bus routing                                                       |
| [`berghain_heavy_industry.tona`](./berghain_heavy_industry.tona)                     | Industrial Techno      | 136 | Eb1 minor    | Warehouse rumble kick, monotonic low-pass filter sweeps, auto-pan, and club limiter chain                                                 |
| [`berlin_hyperdrive.tona`](./berlin_hyperdrive.tona)                                 | Peak-Time Techno       | 136 | Eb1 phrygian | Dark bass-forward club techno, resonant acid sequences, and mono-locked sub foundation                                                    |
| [`deadmau5_strobe_odyssey.tona`](./deadmau5_strobe_odyssey.tona)                     | Progressive House      | 128 | Eb1 minor    | Long-form progressive 16th-note pluck build, evolving filter automation, and melodic drop                                                 |
| [`deep_house_sunset.tona`](./deep_house_sunset.tona)                                 | Deep House             | 122 | Eb2 dorian   | Extended Dorian tine electric-piano voicings, walking sub/mid bass, LFO-modulated ladder filters, and ducking                             |
| [`don_don_donki_miracle_shopping.tona`](./don_don_donki_miracle_shopping.tona)       | J-Pop / Eurobeat       | 167 | F3 major     | CC0-1.0 studio SFZ band (acoustic kit, Latin perc, electric bass, funk guitar, piano, strings, hybrid brass) and Japanese mora SVS vocals |
| [`every_heartbeat_tonight_eurodance.tona`](./every_heartbeat_tonight_eurodance.tona) | 90s Eurodance          | 136 | D2 minor     | Octave bass, rave piano stabs, diva choir, supersaw riff, and +2 semitone final chorus modulation                                         |
| [`flume_flutter_techno.tona`](./flume_flutter_techno.tona)                           | Future Bass / Techno   | 134 | F3 minor     | Granular future-bass chord swells, sliced vocal chops, and off-grid percussion accents                                                    |
| [`hx8_acid_angel_protocol.tona`](./hx8_acid_angel_protocol.tona)                     | Acid Trance            | 138 | F3 minor     | Resonant acid squelch lines, arpeggiated leads, and multi-stage riser transitions                                                         |
| [`hypercore_euphoria_174.tona`](./hypercore_euphoria_174.tona)                       | UK Hardcore            | 174 | F#2 minor    | Rave piano stabs, 174 BPM four-on-the-floor kick, and high-register unison lead                                                           |
| [`hypernova_protocol_anthem.tona`](./hypernova_protocol_anthem.tona)                 | Complextro / Electro   | 130 | F1 minor     | Complextro bass chops alternated with symphonic strings and wide supersaw chords                                                          |
| [`jester_riddim_reel.tona`](./jester_riddim_reel.tona)                               | Riddim Dubstep         | 150 | D1 phrygian  | Half-time 150 BPM stomp, comb/formant metallic bass, and triplet LFO modulation                                                           |
| [`klubnacht_berghain_protocol.tona`](./klubnacht_berghain_protocol.tona)             | Dub Techno             | 138 | Eb1 phrygian | Minor dub chord throws, ping-pong tape delay, and warehouse rumble sub                                                                    |
| [`ladder_runner_dnb.tona`](./ladder_runner_dnb.tona)                                 | Drum & Bass            | 174 | F1 minor     | Two-step 174 BPM break, gliding Reese bass, and zero-delay-feedback `LadderFilter` sweeps                                                 |
| [`obsidian_reactor.tona`](./obsidian_reactor.tona)                                   | Warehouse Techno       | 138 | F1 phrygian  | Hypnotic diode-ladder acid bass, modular ostinatos, and continuous cross-section filter ramps                                             |
| [`overwerk_virtue_odyssey.tona`](./overwerk_virtue_odyssey.tona)                     | Electro / Baroque      | 128 | C1 minor     | Neo-baroque harpsichord/piano arpeggios, orchestral strings/brass, and overdriven French-electro bass drops                               |
| [`phantom_voltage.tona`](./phantom_voltage.tona)                                     | Acid & Melodic Techno  | 138 | D1 minor     | Peak-time acid sequences with phaser pads and sidechained sub-bass                                                                        |
| [`schlager_happy_birthday.tona`](./schlager_happy_birthday.tona)                     | Popschlager / Discofox | 128 | F2 major     | Sung `Voice` hook, arena choir, festive brass/accordion, and `+ 2semitones` G-major key change                                            |
| [`schwarze_sonne.tona`](./schwarze_sonne.tona)                                       | Hypnotic Techno        | 133 | D1 phrygian  | Berlin techno using `harmony`, `.follow()`, and shared `Bus` group chains                                                                 |
| [`velvet_hours_deep_house.tona`](./velvet_hours_deep_house.tona)                     | Deep House             | 132 | F1 minor     | Standard-library `use instruments.*` deep house presets, tresillo electric-piano swells, and dub chord throws                             |
| [`wab_reactor_dubstep.tona`](./wab_reactor_dubstep.tona)                             | Heavy Dubstep          | 140 | F1 minor     | Half-time stomp, 3-layer 200 Hz snare, 4-speed clock-synced FM + saw formant wobbles, and `last()` fills                                  |

### Synth Classics & Synthwave

| File                                                                                   | Genre / Style               |  BPM   | Key / Scale | Tona Features Demonstrated                                                                          |
| :------------------------------------------------------------------------------------- | :-------------------------- | :----: | :---------- | :-------------------------------------------------------------------------------------------------- |
| [`despacito_maldito_electro_chiptune.tona`](./despacito_maldito_electro_chiptune.tona) | Electro Chiptune            |  112   | B2 minor    | 8-bit pulse/triangle synthesis fused with dembow reggaeton percussion                               |
| [`fade_to_grey_tube_odyssey.tona`](./fade_to_grey_tube_odyssey.tona)                   | 80s Synth-Pop               |  115   | D1 minor    | New Romantic analog bass sequencer, tube saturation, and gated snare                                |
| [`hot_butter_popcorn_1972.tona`](./hot_butter_popcorn_1972.tona)                       | Early Modular Pop           | 134.07 | B1 minor    | 1972 staccato 4-pole transistor ladder pluck articulation and counterpoint voices                   |
| [`hx8_hackceler8_chiptune_anthem.tona`](./hx8_hackceler8_chiptune_anthem.tona)         | Arcade Chiptune             |  128   | F4 minor    | Fast arpeggiated square-wave leads, bitcrushed percussion, and boss-stage key shifts                |
| [`jan_hammer_crocketts_theme_1984.tona`](./jan_hammer_crocketts_theme_1984.tona)       | 80s TV Synthwave            | 95.52  | D2 minor    | 1984 vintage PCM drum groove, palm-muted eighth-note bass ostinato, and expressive pitch-glide lead |
| [`jarre_equinoxe_pt4_1978.tona`](./jarre_equinoxe_pt4_1978.tona)                       | Berlin School / Space Synth | 113.68 | A1 minor    | Analog step sequences, swirling analog phaser string ensemble, and white-noise wind sweeps          |
| [`jarre_oxygene_pt2_1976.tona`](./jarre_oxygene_pt2_1976.tona)                         | Analog Synth Classic        | 115.65 | G1 minor    | Baroque analog synth counterpoint, panning delay lines, and resonant filter sweeps                  |
| [`jarre_oxygene_pt4_1976.tona`](./jarre_oxygene_pt4_1976.tona)                         | Analog Synth Anthem         | 125.9  | C2 minor    | Swung 12/8 pulse with phaser pads and soaring portamento melody                                     |
| [`kavinsky_testarossa_nightdrive.tona`](./kavinsky_testarossa_nightdrive.tona)         | Nightdrive Synthwave        |  124   | D3 minor    | Rolling octave bass, gated reverb snare, warm analog brass, FM bell chimes, and +2 semitone climax  |
| [`neon_rain_on_tokyo_bay_citypop.tona`](./neon_rain_on_tokyo_bay_citypop.tona)         | 80s City Pop                |  116   | F1 minor    | Slap/synth funk bass, crystalline FM electric piano, and brass section stabs                        |
| [`opxy_cyber_jam.tona`](./opxy_cyber_jam.tona)                                         | Cyberpunk Electro           |  138   | F#2 dorian  | Syncopated electro groove, 4-operator FM crystal chords, and panned pluck arpeggios                 |
| [`vangelis_chariots_of_fire_1981.tona`](./vangelis_chariots_of_fire_1981.tona)         | Cinematic Synth             | 68.34  | Db2 major   | Expressive analog poly-brass swells, acoustic grand piano voicings, and repeating 16th-note pulse   |
| [`vangelis_pulstar_1976.tona`](./vangelis_pulstar_1976.tona)                           | Cosmic Sequencer            |  122   | F1 minor    | 16th-note analog sequencer pulse, brass fanfare lead, and stereo tape-echo repeats                  |

### Hip-Hop, Lo-Fi, Breakbeat, Latin & Jazz

| File                                                                     | Genre / Style               | BPM | Key / Scale          | Tona Features Demonstrated                                                                                                           |
| :----------------------------------------------------------------------- | :-------------------------- | :-: | :------------------- | :----------------------------------------------------------------------------------------------------------------------------------- |
| [`bamboo_cipher_lofi_boombap.tona`](./bamboo_cipher_lofi_boombap.tona)   | Lo-Fi Boom-Bap              | 90  | E2 minor             | 1990s East-Coast drums, breathy panflute hook, upright bass, and vinyl tape saturation                                               |
| [`cumbia_electrica_selva_neon.tona`](./cumbia_electrica_selva_neon.tona) | Cumbia Eléctrica            | 96  | A3 minor             | Colombian percussion (`bombo`, `tambores`, `guacharaca`), upright tumbao, accordion, marimba, and chicha guitar                      |
| [`ferrolith_2050.tona`](./ferrolith_2050.tona)                           | Glitch / IDM                | 108 | D1 minor             | Polymetric patterns, conditional step modifiers, FM percussion, and resonant filters                                                 |
| [`fractured_halo_breakbeat.tona`](./fractured_halo_breakbeat.tona)       | Atmospheric Breakbeat       | 132 | F2 minor             | Sliced `Sample` breakbeat, 17-voice hand-percussion kit, grain-delayed vocal chops, and Reese bass                                   |
| [`fuego_nocturno.tona`](./fuego_nocturno.tona)                           | Reggaeton / Afro-Cuban Funk | 105 | G2 phrygian_dominant | 3-3-2 dembow drums, Cuban electric-piano montuno, mambo brass, vocal hook, and tresillo sub-bass                                     |
| [`ko2_hiphop_groove.tona`](./ko2_hiphop_groove.tona)                     | Neo-Soul Hip-Hop            | 92  | C2 minor             | Swung boom-bap neo-soul chords, pitched sub-boom and Reese bassline, and vinyl filter breakdown                                      |
| [`miami_neon_cruising_lofi.tona`](./miami_neon_cruising_lofi.tona)       | Lo-Fi Chillwave             | 85  | Ab2 minor            | Nocturnal chillwave with warm analog chorus pads, 4-operator FM keys, and tape wow/flutter                                           |
| [`midnight_village_vanguard.tona`](./midnight_village_vanguard.tona)     | Modal Nu-Jazz               | 110 | C2 dorian            | Acoustic/electric quintet with walking upright bass, brushed ride, tine electric-piano comping, and horn solo                        |
| [`punch_in_circus.tona`](./punch_in_circus.tona)                         | Live-FX Breakbeat           | 126 | A2 minor             | Performance `.stutter()`, `.tape_stop()`, and punch-in FX transitions                                                                |
| [`sunlit_meadow_lofi.tona`](./sunlit_meadow_lofi.tona)                   | Chillhop                    | 86  | D2 major             | Warm D-major groove with global `swing: 0.14`, tine electric piano, spring-reverb nylon guitar, FM kalimba, and ladder-filtered lead |
| [`viceroy_chamber_vaporwave.tona`](./viceroy_chamber_vaporwave.tona)     | Indie-Psych / Vaporwave     | 86  | F#3 dorian           | Tape-warped chorus guitar, warm tine electric piano, and slowed drum machine groove                                                  |

### Vocal & Choir Synthesis

| File                                                                         | Genre / Style          | BPM | Key / Scale | Tona Features Demonstrated                                                                                                             |
| :--------------------------------------------------------------------------- | :--------------------- | :-: | :---------- | :------------------------------------------------------------------------------------------------------------------------------------- |
| [`euromir_vitas_orbital_rapture.tona`](./euromir_vitas_orbital_rapture.tona) | Operatic Eurodance     | 140 | D2 minor    | Formant `Voice(#shimmer)` countertenor hook + `.pitch_lock(#chord)` 4-voice choir                                                      |
| [`midnight_signal_vocal_anthem.tona`](./midnight_signal_vocal_anthem.tona)   | Synth-Pop Vocal Anthem | 124 | F3 minor    | Lyric-sung `Voice(model: #flm)` multiline syllables aligned to `harmony` with `.pitch_lock(#chord)` backing choir                      |
| [`vitalic_stamina_2012.tona`](./vitalic_stamina_2012.tona)                   | Electro Vocoder        | 133 | G1 minor    | Speech-phrase `Voice(model: #flm)` routed to dry megaphone and 24-band `.vocoder()`, `resample()`, `macro`s, and `< #base` inheritance |

### Ambient & Soundscapes

| File                                                                                 | Genre / Style     | BPM | Key / Scale | Tona Features Demonstrated                                                                          |
| :----------------------------------------------------------------------------------- | :---------------- | :-: | :---------- | :-------------------------------------------------------------------------------------------------- |
| [`ambient_lydian_drift.tona`](./ambient_lydian_drift.tona)                           | Ambient Pad Drift | 84  | F3 lydian   | Evolving F-Lydian polyphonic pads, shimmer reverb, slow LFO modulation, and beatless harmonic drift |
| [`gothic_cathedral_bells_soundscape.tona`](./gothic_cathedral_bells_soundscape.tona) | Bell Soundscape   | 96  | D3 lydian   | Inharmonic FM/modal church bell partials, bourdon strikes, and long cathedral reverb tails          |
| [`rocket_takeoff_ambient_odyssey.tona`](./rocket_takeoff_ambient_odyssey.tona)       | Space Ambient     | 84  | D3 lydian   | Filtered noise/sub acoustic liftoff sequence resolving into a weightless D-Lydian space drift       |

### Shared Instrument Racks & Pattern Libraries (`examples/lib/*.tona`)

| File                                                                               | Parent Composition                                                                   | Contents                                                                              |
| :--------------------------------------------------------------------------------- | :----------------------------------------------------------------------------------- | :------------------------------------------------------------------------------------ |
| [`lib/don_don_donki_patterns.tona`](./lib/don_don_donki_patterns.tona)             | [`don_don_donki_miracle_shopping.tona`](./don_don_donki_miracle_shopping.tona)       | Reusable drum, Latin percussion, and melodic patterns                                 |
| [`lib/don_don_donki_rack.tona`](./lib/don_don_donki_rack.tona)                     | [`don_don_donki_miracle_shopping.tona`](./don_don_donki_miracle_shopping.tona)       | Channel strips, SFZ band instruments, SVS vocal voices, shared buses, and routing     |
| [`lib/every_heartbeat_rack.tona`](./lib/every_heartbeat_rack.tona)                 | [`every_heartbeat_tonight_eurodance.tona`](./every_heartbeat_tonight_eurodance.tona) | Light studio master, plate ambience, and multi-voice Eurodance instrument palette     |
| [`lib/flume_flutter_rack.tona`](./lib/flume_flutter_rack.tona)                     | [`flume_flutter_techno.tona`](./flume_flutter_techno.tona)                           | Linear `MasterBus`, granular synths, vocal samplers, and routing                      |
| [`lib/fractured_halo_rack.tona`](./lib/fractured_halo_rack.tona)                   | [`fractured_halo_breakbeat.tona`](./fractured_halo_breakbeat.tona)                   | Breakbeat instrument rack, FX chains, and LFO modulation routing                      |
| [`lib/obsidian_reactor_rack.tona`](./lib/obsidian_reactor_rack.tona)               | [`obsidian_reactor.tona`](./obsidian_reactor.tona)                                   | Industrial percussion, diode-ladder bass, modulators, FX buses, and mastering routing |
| [`lib/schlager_happy_birthday_rack.tona`](./lib/schlager_happy_birthday_rack.tona) | [`schlager_happy_birthday.tona`](./schlager_happy_birthday.tona)                     | Clean light master, sung vocal/choir voices, and Popschlager instrument palette       |
| [`lib/vitalic_stamina_rack.tona`](./lib/vitalic_stamina_rack.tona)                 | [`vitalic_stamina_2012.tona`](./vitalic_stamina_2012.tona)                           | French-electro drum engine, vocoder voices, shared buses, and routing                 |
| [`lib/wab_reactor_rack.tona`](./lib/wab_reactor_rack.tona)                         | [`wab_reactor_dubstep.tona`](./wab_reactor_dubstep.tona)                             | Heavy dubstep drum kit, 3-layer 200 Hz snare, wobble synths, and mastering routing    |

---

## 2. Modular 11-Movement Suite (`examples/prometheus_lattice/`)

See [`prometheus_lattice/README.md`](./prometheus_lattice/README.md) for the full movement-by-movement breakdown.

- **Entry point**: [`prometheus_lattice/prometheus_lattice_epos.tona`](./prometheus_lattice/prometheus_lattice_epos.tona)
- **Shared libraries**: [`prometheus_lattice/lib/leitmotifs.tona`](./prometheus_lattice/lib/leitmotifs.tona) and [`prometheus_lattice/lib/westlake_console.tona`](./prometheus_lattice/lib/westlake_console.tona)
- **Movements (`01`–`11`)**: 11 modular `.tona` files under `examples/prometheus_lattice/movements/` demonstrating multi-file `use` imports, shared studio bus consoles, and smooth cross-tempo `morph:` transitions from 88 BPM ambient to 170 BPM drum & bass.

---

## 3. Audio-Reactive GPU Shaders (`examples/visuals/`)

See [`visuals/README.md`](./visuals/README.md) for the complete 22-showcase index.

- **Shared preset library**: [`visuals/viz_library.tona`](./visuals/viz_library.tona)
- **Showcases (`01`–`22`)**: 22 self-contained `.tona` scripts covering all 18 built-in `VideoOut` 3D/SDF scenes (`01`–`17`, `19`–`20`), multi-scene transition choreography (`13`), and user-authored Tona 2D pixel + 3D SDF shaders compiled directly to WebGPU WGSL (`18`, `21`, `22`).

---

## 4. `tonalang` & `tonband` Crate Examples

### Tona Songs (`crates/tonalang/examples/*.tona`)

| File                                                                                                                       | Genre / Style              |  BPM  | Key / Scale | Tona Features Demonstrated                                                                  |
| :------------------------------------------------------------------------------------------------------------------------- | :------------------------- | :---: | :---------- | :------------------------------------------------------------------------------------------ |
| [`../crates/tonalang/examples/around_the_world.tona`](../crates/tonalang/examples/around_the_world.tona)                   | French-Touch Filter House  | 121.3 | A1 minor    | Syncopated filter-house bassline, talkbox synth hook, and four-on-the-floor disco sidechain |
| [`../crates/tonalang/examples/children_dream_trance.tona`](../crates/tonalang/examples/children_dream_trance.tona)         | 90s Dream Trance           |  138  | F2 minor    | Acoustic piano lead, offbeat trance bass, and stereo delay wash                             |
| [`../crates/tonalang/examples/neon_overdrive_2099.tona`](../crates/tonalang/examples/neon_overdrive_2099.tona)             | Cyberpunk Darksynth        |  124  | F#2 minor   | Dedicated short-decay build roll snare, Reese sub, and 7-stem spectral separation           |
| [`../crates/tonalang/examples/reactive_torus_soundscape.tona`](../crates/tonalang/examples/reactive_torus_soundscape.tona) | Audio-Visual Ambient       |  110  | F2 minor    | Spatial soundscape pairing `VideoOut` modulation with evolving plucks and pads              |
| [`../crates/tonalang/examples/resonance_synthwave.tona`](../crates/tonalang/examples/resonance_synthwave.tona)             | Chillwave / Synthwave      | 87.5  | D2 minor    | Analog poly-chords, detuned lead, and gated drum groove                                     |
| [`../crates/tonalang/examples/sandstorm_tribute.tona`](../crates/tonalang/examples/sandstorm_tribute.tona)                 | Uplifting Trance           |  136  | B1 minor    | 1999 16th-note saw stabs, snare roll builds, and high-energy drop                           |
| [`../crates/tonalang/examples/starlight_horizon_anthem.tona`](../crates/tonalang/examples/starlight_horizon_anthem.tona)   | Festival Progressive House |  128  | F#1 minor   | 8-movement arrangement with pre-limiter `master_ride` macro-dynamics and shimmer bells      |
| [`../crates/tonalang/examples/sunshine_and_soda_pop.tona`](../crates/tonalang/examples/sunshine_and_soda_pop.tona)         | Lo-Fi Chillhop             |  86   | C3 major    | Upbeat C-major tine electric-piano and bass groove                                          |

### Rust Embedding & Game Audio Examples (`.rs`)

Run `tonalang` examples with `cargo run --release -p tonalang --example <name>` and `tonband` examples with `cargo run --release -p tonband --example <name>`:

| File                                                                                                           | Crate      | Tona / DSP Features Demonstrated                                                                                                               |
| :------------------------------------------------------------------------------------------------------------- | :--------- | :--------------------------------------------------------------------------------------------------------------------------------------------- |
| [`../crates/tonband/examples/embedded_modular_synth.rs`](../crates/tonband/examples/embedded_modular_synth.rs) | `tonband`  | Standalone `EmbeddedModularGraph` (`PolySynth -> ZdfFilter -> Reverb -> MasterBus`) modulating filter cutoff in O(1) and writing 16-bit WAV    |
| [`../crates/tonband/examples/game_audio_callback.rs`](../crates/tonband/examples/game_audio_callback.rs)       | `tonband`  | 60 FPS game loop triggering polyphonic SFX, chord pads, pitch bend, and filter modulation into pre-allocated planar callback buffers           |
| [`../crates/tonalang/examples/game_adaptive_music.rs`](../crates/tonalang/examples/game_adaptive_music.rs)     | `tonalang` | Adaptive game soundtrack driving `AudioRuntime` through exploration, live danger filter ramp, bar-quantized boss reload, and warm victory seek |
| [`../crates/tonalang/examples/render_jazz.rs`](../crates/tonalang/examples/render_jazz.rs)                     | `tonalang` | Compiles an inline modal jazz Tona string via `tonalang::compile` and streams stereo WAV via `EncodedAudioSink`                                |
| [`../crates/tonalang/examples/render_lofi.rs`](../crates/tonalang/examples/render_lofi.rs)                     | `tonalang` | Offline rendering of a filter-automated lo-fi beat to WAV via `AudioRuntime` and `EncodedAudioSink`                                            |
| [`../crates/tonalang/examples/render_track.rs`](../crates/tonalang/examples/render_track.rs)                   | `tonalang` | End-to-end Rust API example compiling, loading, and rendering a multi-section electronic track via `EncodedAudioSink`                          |

---

## 5. Browser (`AudioWorklet`) & Node.js WASM Embedding (`tonband`)

- **Browser `AudioWorklet` + WebAssembly (`examples/web_embedding/`)**: See [`web_embedding/README.md`](./web_embedding/README.md) for `audio_engine_worklet/` (`WasmModularGraph`), `tona_live_embed/` (`WasmAudioRuntime`), and [`web_embedding/tona_live_embed/starter_patch.tona`](./web_embedding/tona_live_embed/starter_patch.tona) (124 BPM, C3 minor).
- **Node.js WASM SDK (`examples/node_embedding/`)**: See [`node_embedding/README.md`](./node_embedding/README.md) for [`node_embedding/audio_engine_node.mjs`](./node_embedding/audio_engine_node.mjs) (modular synth graph), [`node_embedding/tona_node.mjs`](./node_embedding/tona_node.mjs) (validation, autocomplete, quantized hot-reload, offline WAV/FLAC), and [`node_embedding/adaptive_game_music.mjs`](./node_embedding/adaptive_game_music.mjs) (`#explore` -> `#combat` -> `#victory` dynamic introspection, macro modulation, and scene morphing) built on `tonband` and `tonband/worklet`.
