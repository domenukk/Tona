# DSP Module Catalog (160+ Modules), 128-Pad `DrumRackNode`, Bitwig `ModulationMatrix` & Sandboxed Plugin Host

**Status:** Canonical Specification (`Track Group W` & `Track Group X` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates:** `crates/tonband/src/modules/drum_rack/`, `crates/tonband/src/modulation/`, `crates/tonband/src/dsp/`, `crates/tonband-plugin-host`, `crates/tonband-clap-host`
**Related Docs:** [`aaa_subblock_scheduling_envelopes_and_voices.md`](./aaa_subblock_scheduling_envelopes_and_voices.md), [`aaa_dsp_filters_and_oversampling.md`](./aaa_dsp_filters_and_oversampling.md), [`remote_vst_streaming_and_hybrid_rendering_bridge.md`](./remote_vst_streaming_and_hybrid_rendering_bridge.md)

---

## 1. Executive Summary & Real-Time Engine Invariants

At the core of Tona Studio is `crates/tonband`—a SIMD-vectorized (`f32x8`), zero-allocation real-time DSP graph engine paired with `crates/tonalang/stdlib/` (`44` level-matched instrument presets and `6` calibrated drum kits).

Every module in the Collaborative DAW strictly enforces five real-time audio engineering invariants established in **Tracks A – R**:

1. **Sample-Accurate Sub-Block Event Slicing (`SubBlockSlicer`, `Track A.1`)**: All instruments (`PolySynthNode`, `SynthNode`, `FmSynthNode`, `SamplerNode`, `DrumMachineNode`, `WavetableNode`, and `DrumRackNode`) slice each 256-sample block at exact `TimedMidiEvent::timing` boundaries (`NoteOn`, `NoteOff`, `PitchBend`, `ChannelPressure`, `PolyPressure`, `CC74`) with `0` intra-block timing jitter.
2. **True Implicit ZDF Filters & Polyphase HIIR Oversampling (`Tracks B.1 – B.4`)**: `ZdfLadderKernel` (Newton-Raphson 4-pole Moog ladder within `< 5 cents` 1V/oct accuracy), `FilterKorg35` (MS-20 dual-diode Sallen-Key), and `FilterDiode` (TB-303 coupled 4-stage ladder) with `2x/4x/8x` 12th-order polyphase IIR / 31-tap linear-phase FIR oversampling and automated Plugin Delay Compensation (`get_latency()`).
3. **Variable-Slope `DahdsrEnvelope`, `VelocityMatrix` & 8-Tap Sinc `MipMappedSampleBuffer` (`Tracks C – D`)**: Independent amp and filter DAHDSR envelopes (`Osc/Sample -> Voice VCF -> VCA -> Pan`), multi-velocity equal-power crossfaded zones, Round-Robin cycling (`#cycle`, `#random`, `#no_repeat`), and Kaiser-windowed ($\beta = 7.8$) 8-tap sinc MIP-mapped playback (`< -65 dBFS` upward-transpose aliasing).
4. **Ableton 12-Grade 128-Pad `DrumRackNode` (`Track W.1`)**: 128 MIDI note pads with independent generator + insert FX sub-chains, 16 choke groups (`2.0 ms` anti-click `FastRelease`), 16 internal send/return buses, and dedicated multi-stem outputs (`out_kick`, `out_snare`, `out_hat_closed`, `out_hat_open`, `out_perc`, `out_aux_1..4`).
5. **Bitwig 5-Grade Universal `ModulationMatrix` (`Track X.1`)**: Graph-wide modulators (`LfoModulator`, `MsegCurveModulator`, `AudioRateEnvelopeModulator`, `StepSequencerModulator`, `MacroKnobModulator` `1..16`) streaming 60 FPS `ActiveModulationSnapshot` ring telemetry to Flutter's `TactileRotaryKnob`s with zero heap allocations.

---

## 2. Complete 160+ DSP Module & `stdlib` Catalog

| Category                               | Core `crates/tonband` Nodes & `stdlib` Coverage                                                                                                                                                                                                                                                                                                                                                                |
| :------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Synthesizers & Generators (22)**     | `PolySynthNode` (`#saw`, `#pulse`, `#piano`, `#rhodes`, `#sax`, `#horns`, `#strings`, `#guitar`, `#vibes`, `#upright`), `SynthNode`, `WavetableNode` (`.from_sample`), `FmSynthNode`, `PhaseDistortionNode` (`#cz_saw`..`#cz_reso_trapezoid`), `VectorSynthNode` (2D orbital morph), `SubharmonicNode` ($f_0 / 1..16$), `ModalSynthNode`, `WaveguideNode`, `FormantNode`, `GranularNode`, `ChordResonatorNode` |
| **Samplers, Clips & Drums (10)**       | `DrumRackNode` (128 pads), `DrumMachineNode`, `SamplerNode` (`MipMappedSampleBuffer`), `AudioClipNode`, `WarpNode` (`#beats`, `#tones`, `#texture`, `#repitch`, `#complex`, `#complex_pro`), `KickSynthNode`, `SnareSynthNode`, `HiHatSynthNode`, `ClapSynthNode` + `44` `stdlib/instruments/*.tona` & `6` `stdlib/drums/kits.tona`                                                                            |
| **ZDF Filters & EQ (14)**              | `LadderFilterNode`, `ZdfFilterNode` (`#ladder24`, `#korg35_lp`, `#korg35_hp`, `#diode`, `#svf_lp/hp/bp/notch`), `EqNode`, `LinearPhaseEqNode`, `DynamicEqNode`, `SpectralDemaskNode`, `FormantFilterNode`, `CombFilterNode`                                                                                                                                                                                    |
| **Dynamics & Mastering (14)**          | `CompressorNode` (`sc_hpf_hz`, `auto_release`), `MultibandCompressorNode`, `UpwardCompressorNode` (OTT), `LimiterNode`, `TruePeakMaximizerNode` (`LookaheadGainEnvelope`), `LoudnessNormalizerNode`, `SpectralBalancerNode`, `SoftClipperNode` (`4x` HIIR), `TransientShaperNode`, `MultibandTransientNode` (24 dB/oct LR), `MasterBusNode`                                                                    |
| **Space, Time & Vintage (18)**         | `ReverbNode` (`FdnReverb` with 4 Schroeder diffusers + quadrature LFO), `SpringReverbNode`, `ShimmerReverbNode`, `DelayNode`, `PingPongDelayNode`, `MultiTapDelayNode` (8 pitch/reverse taps), `GrainDelayNode`, `ChorusNode`, `FlangerNode`, `PhaserNode`, `TapeEffectNode`, `LoFiDeckNode` (head bump, azimuth, dropouts, crackle), `CodecLossNode` (MDCT Bark masking), `StereoImagerNode`, `MonoMakerNode` |
| **Universal Modulators & Logic (14)**  | `LfoModulator`, `MsegCurveModulator`, `AudioRateEnvelopeModulator`, `StepSequencerModulator`, `MacroKnobModulator` (`1..16`), `MacroRackNode` (`MidSideSplit`, `Multiband3WaySplit`), `EnvelopeFollowerNode`, `TuringMachineNode`, `MarkovSequencerNode`, `LogicGateNode` (ratchet bursts)                                                                                                                     |
| **Metering, Visuals & Stage I/O (14)** | `VideoOutNode` (8-stem `VisualFrameUniforms` $\to$ 16 `tona-video` GPU scenes), `LufsMeterNode` (BS.1770 momentary/short-term/integrated control outputs), `TruePeakMeterNode`, `VisualizerNode`, `OscOutNode`, `DmxOutNode` (Art-Net `0x5000`), `MidiOutputNode`, `ControlVoltageOutNode` (DC-coupled `1V/oct`), `ShmSinkNode`, `NetworkDspNode`                                                              |
| **Sandboxed Plugin Hosting (6)**       | `SandboxedVst3Node` (`tonband-plugin-host`), `ClapNode` (`tonband-clap-host`), `AuPluginHost`, `RemoteStemReceiverNode` (Tier 1 Opus/PCM), `VstemFreezeNode` (Tier 2 24-bit FLAC)                                                                                                                                                                                                                              |

---

## 3. Ableton 12-Grade 128-Pad `DrumRackNode` (`crates/tonband/src/modules/drum_rack/`)

```
┌─────────────────────────────────────────────────────────────────────────────────────────────────┐
│                             #[audio_node] DrumRackNode (128 MIDI Pads)                          │
├─────────────────────────────────────────────────────────────────────────────────────────────────┤
│ Pad 36 (C1 · Kick 909)   ─► [MipMappedSample / KickSynth] ─► [ZDF Filter + Drive] ─► Out: Kick  │
│ Pad 38 (D1 · Snare Crisp)─► [Multi-Vel RR Sampler]        ─► [Send A: 0.35]       ─► Out: Snare │
│ Pad 42 (F#1 · Hat Closed)─► [MipMappedSample]             ─► [Choke Group 1] ◄────┐  Out: HatC  │
│ Pad 46 (A#1 · Hat Open)  ─► [MipMappedSample]             ─► [Choke Group 1] ─────┴─►Out: HatO  │
├─────────────────────────────────────────────────────────────────────────────────────────────────┤
│Sub-Block Event Slicer (`SubBlockSlicer`): Sample-accurate triggering & 2.0 ms FastRelease Choke │
│Multi-Outputs: `out` (0: Stereo Sum), `out_kick` (1), `out_snare` (2), `out_hat_c` (3), `aux1..4`│
└─────────────────────────────────────────────────────────────────────────────────────────────────┘
```

1. **Sample-Accurate Intra-Block Choke Groups (`1..=16`)**:
   - Processed through `SubBlockSlicer::new(midi_events, frames)`.
   - If Pad 46 (`Hat Open`, `choke_group = 1`) is ringing and Pad 42 (`Hat Closed`, `choke_group = 1`) arrives at sample offset `t = 113` within a 256-sample block, Pad 46 renders normally for samples `0..113` and transitions at exact sample `113` to `DahdsrStage::FastRelease` ($\tau = 2.0\text{ ms}$, `96` samples @ `48 kHz`), decaying $> 60\text{ dB}$ with zero click transient.
2. **1-Click "Slice to Drum Rack"**:
   - Calling `Sample("amen.wav").slice_to_drum_rack(16)` runs `detect_transients_spectral_flux`, assigns slices `0..15` to MIDI notes `C1 (36) .. D#2 (51)` on `DrumRackNode` with `choke_group = 1` and `2 ms` fade-outs, and emits a playable `.step([...])` / `.play([...])` sequence into `tracks/*.tona`.

---

## 4. Bitwig 5-Grade Universal `ModulationMatrix` & 60 FPS Ring Telemetry

`crates/tonband/src/modulation/matrix.rs` evaluates all active modulation routes per sub-block and populates a lock-free `ActiveModulationSnapshot` inside `RuntimeTelemetryFrame`:

```rust
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ModulatedParamTelemetry {
    pub node_id_hash: u64,
    pub param_id: u16,
    pub active_modulator_count: u8,
    pub flags: u8,
    /// Static knob base position normalized to [0.0, 1.0].
    pub base_normalized: f32,
    /// Instantaneous post-modulation effective value normalized to [0.0, 1.0].
    pub effective_normalized: f32,
    /// Minimum and maximum excursion bounds over the last 60 FPS frame window.
    pub excursion_min: f32,
    pub excursion_max: f32,
}
```

In Flutter, `TactileRotaryKnob` reads `ModulatedParamTelemetry` at 60–120 FPS to paint the glowing Bitwig modulation arc from `base_normalized` to `effective_normalized` without any main-thread DSP math.

---

## 5. Single-Source-of-Truth `#[derive(ParamEnum)]` & `enum_type` Module Parameter Architecture

### 5.1 Problem Statement: Magic Numbers & 3-Way String Duplication

Historically, discrete mode/algorithm parameters across `crates/tonband/src/modules/` suffered from two forms of drift:

1. **Opaque Numeric Selectors**: Modules such as `FmSynthNode` (`algo: 0..7`, `lfo_shape: 0..3`, `lfo_dest: 0..2`), `ModalSynthNode` (`material: 0..3`), `DelayNode` (`mode: 0..3`), `ReverbNode` (`mode: 0..2`), `DjMixerNode` (`curve: 0..2`), `MultibandCompNode` (`mode: 0..4`), `ChordifierNode` (`chord_type`), and `ControlVoltageOutNode` (`mode: 0..2`) declared integer ranges with prose comments (`0=Saw 1=Sq 2=Tri 3=Sin`), forcing `.tona` scripts to pass magic numbers (`algo: 1` vs `algo: 6`, where `algo: 6` silently turns a 4-op FM synth into an unmodulated 4-sine additive organ).
2. **3-Way Duplication**: Where symbolic tags were supported, the variant list was repeated in three places:
   - The Rust `#[repr(u8)] enum` inside the module,
   - A manual `labels = ["..."]` string list inside `#[inputs(...)]` / `#[parameter(...)]`, and
   - Hand-written `match lower.as_str()` translation tables in `crates/tonalang/src/audio_engine_bridge/wiring_and_params.rs` and `instrument_params.rs`.

### 5.2 Clean Single-Source-of-Truth Design (`ParamEnum` + `#[audio_node]` `enum_type`)

Every discrete choice parameter is defined **once** as a `#[repr(u8)]` Rust enum inside its owning DSP module and referenced by type (`enum_type = ...`) in `#[inputs]` / `#[parameter]`:

1. **`ParamEnum` Trait (`crates/tonband/src/graph/parameter/mod.rs`)**:
   ```rust
   pub trait ParamEnum: Copy + Sized + 'static {
       const COUNT: usize;
       const CANONICAL_TAGS: &'static [&'static str];
       const ALIASES: &'static [(&'static str, usize)];
       fn from_index(idx: usize) -> Option<Self>;
       fn to_index(self) -> usize;
       #[inline]
       #[must_use]
       fn from_param(val: f32) -> Self {
           let rounded = if val.is_finite() && val >= 0.0 {
               (val + 0.5) as usize
           } else {
               0
           };
           Self::from_index(rounded.min(Self::COUNT.saturating_sub(1)))
               .unwrap_or_else(|| Self::from_index(0).expect("non-empty ParamEnum"))
       }
   }
   ```
2. **`#[derive(ParamEnum)]` Proc-Macro (`crates/tonband_macros`)**:
   ```rust
   #[derive(Debug, Clone, Copy, PartialEq, Eq, ParamEnum)]
   #[repr(u8)]
   pub enum FmAlgorithm {
       /// 4 -> 3 -> 2 -> 1 (Serial 4-op cascade)
       #[param_enum(tag = "cascade", aliases = ["serial", "4_3_2_1"])]
       Cascade = 0,
       /// (4 + 3) -> 2 -> 1 (Branched dual-modulator bell/metallic stack)
       #[param_enum(tag = "bell", aliases = ["branched", "dual_mod", "inharmonic"])]
       Bell = 1,
       /// 4 -> (3 + 2) -> 1 (Y-split parallel modulator stack)
       #[param_enum(tag = "split", aliases = ["y_split", "parallel_mod"])]
       Split = 2,
       /// (4 -> 3) + (2 -> 1) (Dual 2-op pairs)
       #[param_enum(tag = "dual_pair", aliases = ["pairs", "epiano", "two_by_two"])]
       DualPair = 3,
       /// (4 -> 3 -> 2) + 1 (3-op stack + fundamental carrier)
       #[param_enum(tag = "stack_plus_sub", aliases = ["three_plus_one"])]
       StackPlusSub = 4,
       /// (4 -> 3) + 2 + 1 (1 modulated pair + 2 additive carriers)
       #[param_enum(tag = "pair_plus_two", aliases = ["organ_bell"])]
       PairPlusTwo = 5,
       /// 4 + 3 + 2 + 1 (4 parallel additive sine carriers)
       #[param_enum(tag = "additive", aliases = ["parallel", "drawbars", "organ", "carriers"])]
       Additive = 6,
       /// 4 -> (3 + 2 + 1) (Single modulator driving 3 parallel carriers)
       #[param_enum(tag = "fanout", aliases = ["brass", "broad", "pad"])]
       Fanout = 7,
   }
   ```
3. **`enum_type = T` in `#[inputs]` and `#[parameter]` (`crates/tonband_macros`)**:
   ```rust
   algo(
       Control,
       enum_type = FmAlgorithm,
       default = 0.0,
       doc = "FM Operator Routing Algorithm"
   ),
   ```
   `#[audio_node]` expands `enum_type = T` into:
   - `min = 0.0`, `max = (<T as ParamEnum>::COUNT - 1) as f32`, `integer = true`,
   - `.as_enum_with_aliases(<T as ParamEnum>::CANONICAL_TAGS, <T as ParamEnum>::ALIASES)` on `ParameterDefinition`,
   - Typed accessor `pub fn algo_enum(&self) -> FmAlgorithm { FmAlgorithm::from_param(self.algo) }` so the module's DSP loop matches exhaustively on `FmAlgorithm` variants instead of raw integers.
4. **Universal Bridge, Lens, Formatter & UI Propagation**:
   - `ParameterDefinition::resolve_enum_tag(&self, tag: &str) -> Option<f32>` matches both `enum_labels` (`CANONICAL_TAGS`) and `enum_aliases` (`ALIASES`) case-insensitively.
   - `tonalang` (`wiring_and_params.rs` and `instrument_params.rs`) resolves `Fm(algo: #bell)`, `Delay(mode: #spring)`, `ModalSynth(material: #metal)`, etc. through `GLOBAL_MODULE_REGISTRY` with zero hardcoded per-module `match` tables.
   - `ModuleParamSchema` (`lens/module_params.rs`), `tona-fmt`, `gen_reference_docs`, `Tona` (`DeviceCardEnumTagPills`), and `Tona` (`RadioGroup`) automatically surface the canonical `#tag` names everywhere.

---

## 6. Verification & Quality Gates

1. `test_drum_rack_node_zero_alloc_and_intra_block_sample_accurate_choke`: Verify `DrumRackNode` processes 1,000 blocks under `TrackingAllocator` with `0` heap allocations and executes `choke_group` fast-release at exact intra-block sample offsets.
2. `test_universal_modulation_matrix_telemetry_matches_dsp_audio_excursion`: Modulate `LadderFilterNode.cutoff` with an `LfoModulator` + `MacroKnobModulator`; assert `ModulatedParamTelemetry.effective_normalized` matches the internal filter coefficient cutoff within `< 1e-5`.
3. `test_param_enum_ssot_roundtrip_and_zero_bridge_hardcoding`: Verify every `enum_type` parameter across `GLOBAL_MODULE_REGISTRY` round-trips all `CANONICAL_TAGS` and `ALIASES` through `ParameterDefinition::resolve_enum_tag`, `tonalang` evaluation, `ModuleParamSchema`, and `gen_reference_docs`.

---

## 7. Optional Proper `ferrisLM` Multimodal RVQ & Singing Vocal Synthesis (`Voice`, `ML.73` — Shipped)

### 7.1 Dual Neural Path Separation (`PocketTTS` vs Multimodal RVQ)

- **`PocketTTS` Speech + PSOLA/WSOLA Path (`VoiceSynthModel::PocketTts` / `#pocket_tts`, `#flm` fallback)**: Resolves `tts_b6369a24.safetensors` / `pocket-tts/model.safetensors` in `crates/tonband/src/dsp/vocal_synth/neural_models/mod.rs` (`PocketTtsModel`) and aligns conversational speech onto target notes via `sung_syllables/td_psola.rs`. Because `PocketTtsModel` generates unpitched speech, wide singing intervals (> 1 octave) are bounded by WSOLA/PSOLA ratio limits (`0.65..1.78`).
- **Multimodal RVQ Singing Path (`VoiceSynthModel::FerrisLmRvq` / `#flm_rvq`, `#edge0`, or `#flm` when an RVQ vocoder or `$FLM_SERVE_URL` is active)**: Implemented in `crates/tonband/src/dsp/vocal_synth/neural_models/rvq_sung.rs` using `flm_model::modules::audio::AudioSpeechDecoder` (`speech_vocoder.rvq.{q}.weight`, `speech_vocoder.upsample_conv.{weight,bias}`) or a live `flm-serve` `POST /v1/audio/speech` HTTP endpoint.

### 7.2 Shipped `ML.73` Architecture (`AudioSpeechDecoder` RVQ + Per-Syllable Pitch Conditioning)

1. **Strongly-Typed `VoiceSynthModel` Selection**: `VoiceSynthModel` (`crates/tonband/src/dsp/vocal_synth/mod.rs`) distinguishes `Formant` (`#formant`), `FerrisLm` (`#flm`), `PocketTts` (`#pocket_tts`), and `FerrisLmRvq` (`#flm_rvq`, `#edge0`, `#rvq`). In `crates/tonalang/src/evaluator/expressions/voice_and_resample/mod.rs`, requesting `#flm`, `#pocket_tts`, `#flm_rvq`, or `#edge0` when its corresponding backend is absent emits `DiagnosticCode::ModelNotInstalled` (`SEVERITY_ERROR`) with zero silent downgrade.
2. **Header-Only Safetensors Probing, Cached `AudioSpeechDecoder`, & `flm-serve` Routing**: `neural_models/rvq_sung.rs` inspects the 8-byte + JSON `.safetensors` header (`SpeechVocoderSafetensorsHeader`) via `$FLM_VOICE_MODEL` and `$FLM_MODEL_DIR` without loading multi-gigabyte weights during availability checks, caches `Arc<AudioSpeechDecoder>` in `CACHED_RVQ_VOCODER`, checks process-registered `AudioSpeechDecoder::try_from_registered_checkpoint`, and routes `FlmServeAudioSpeechRequest` (`rvq_tokens: Some(...)`) over `std::net::TcpStream` HTTP/1.1 to `$FLM_SERVE_URL/v1/audio/speech` (decoded via `WavReader::from_bytes`).
3. **Per-Syllable `(f0_hz, duration_sec, vowel)` Conditioning (`SyllableVocalConditioning`)**: `synthesize_sung_phrase` (`sung_syllables/mod.rs`) bypasses `td_psola` WSOLA completely for `FerrisLmRvq` (and `#flm` when `should_prefer_rvq_for_flm()` is true). Each `SungSyllableNote` is conditioned via `SyllableVocalConditioning`, encoded to multi-codebook RVQ frames (`encode_pcm_to_rvq_tokens`), decoded via `synthesize_rvq_tokens` / `flm-serve`, decomposed into 4 zero-phase spectral sub-bands (`350 / 800 / 1350 Hz`), and rendered with continuous phase-coherent Fant-LF glottal harmonics at exact `inst_f0` (`< 10 cents` across 2+ octaves) and exact `note.duration_sec` length.

---

## 8. `FormantNode` `mix`/`resonance` Separation & $O(1)$ Sub-Block Runtime Control Slicing (`ML.76`)

1. **`FormantNode` Independent Resonator `Q` (`resonance`) vs. Wet/Dry Blend (`mix`) (`crates/tonband/src/modules/formant.rs`, `registry.rs`, `param_translation.rs`)**:
   - Previously, `FormantNode` hardcoded `const FORMANT_Q: f32 = 10.0` and used `resonance` (`min = 0.5, max = 1.0`) directly as the wet/dry blend (`y[n] = (1 - resonance) * x[n] + resonance * shaped`), while `MODULE_FORMANT.parameter_aliases` lacked `"mix"` / `"wet"`. Consequently, `.formant(vowel: ..., res: 0.74, mix: 0.24)` and `track.formant.mix` automations silently dropped `mix` and locked the node at `74%` wet.
   - `FormantNode` now aliases `("mix", "resonance")` and `("wet", "resonance")` in `MODULE_FORMANT`, lowers the wet/dry `resonance` floor in `#[inputs]` to `min = 0.0, max = 1.0` (so both `set_parameter_impl` and `Param::modulated` / `ModMapConfig` allow full `0.0..=1.0` excursions), registers `(MODULE_FORMANT, PARAM_VOWEL)` and `(MODULE_FORMANT, PARAM_RESONANCE)` in `NATIVE_RELATIVE_MOD_TARGETS` (`modulation_mapping.rs:31-33`) so audio-rate modulation cables (`lfo -> formant.vowel`) use relative offsets (`center = 0.0`) rather than double-adding the base parameter, scales resonator $Q \in [4.0, 18.0]$ from `res` when both `res` and `mix` are supplied on `.formant(...)`, and routes `track.formant.mix` automations to the wet/dry blend.
2. **$O(1)$ `AutomationCurve::is_db` Precomputation & Target-Scoped Step-Lock Pass Slicing (`crates/tonalang/src/runtime/{types,control_slicing}.rs`)**:
   - Storing `pub is_db: bool` directly on `AutomationCurve` inside `parse_automation_event` eliminates `is_db_automation_curve`'s $O(E)$ linear scan over `sorted_events` and `current_graph.events` on every active automation curve on every 32-frame control pass (`~134 billion` event inspections on a 283-node full-length song).
   - Scoping `event_needs_pass_boundary` in `control_slicing.rs` to check whether `active_step_locks` contains an entry for `event.target_id`'s `NodeId` (rather than `!self.active_step_locks.is_empty()` globally) prevents a step lock on one instrument from forcing sub-block graph pass boundaries on every `note_on` of unrelated instruments.
3. **Sample-Rate-Invariant `VocoderNode` Envelope Follower (`crates/tonband/src/modules/vocoder.rs`)**:
   - Scaling the `44.1 kHz`-calibrated per-sample constants `ENVELOPE_ATTACK_COEFF = 0.005` (`~4.5 ms` @ `44.1 kHz`) and `ENVELOPE_RELEASE_COEFF = 0.02` (`~1.1 ms` @ `44.1 kHz`) via `VocoderNode::sample_rate_envelope_coeff` ($\alpha(f_s) = 1 - (1 - \alpha_{44.1\text{k}})^{44100 / f_s}$) preserves bit-identical `44.1 kHz` behavior while keeping vocoder envelope articulation invariant across `44.1 kHz`, `48 kHz`, and `96 kHz`.
