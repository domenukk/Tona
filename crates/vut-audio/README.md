# `vut-audio`

Audio-production and DAW UI widgets built on top of the generic [`vut`](https://github.com/domenukk/vibevy/blob/main/crates/vut/README.md) Bevy UI toolkit.

## Included Widgets

- **Sequencing & Notation**: `ArrangementTimeline`, `PianoRoll`, `PitchEditor`, `ScoreEditor`, `CCLane`, `SessionLauncher`, `FollowActionsWidget`, `GrooveBox`, `MicrotonalScale`.
- **Mixing & Metering**: `MixerPanel`, `ChannelStrip`, `AdvancedMeter`, `CorrelationMeter`, `SpectrumAnalyzer`, `SpectrumSplit`, `SendRoutingUi`, `TrackGrouping`, `TransportBar`, `ArcadeRecordButton`.
- **Envelopes & Sound Design**: `AutomationCurve`, `CustomEnvelope`, `ExpressionMapEditor`, `GranularWaveform`, `ModularGrid`.
- **Studio Workflow**: `FileBrowser`, `PluginManagerWidget`, `ExportDialogWidget`, `StemExportWidget`, and optional pure-Rust `VideoPlayer` (`video` feature: H.264/VP9 in MP4/MOV/MKV/WebM, VP9 IVF, Y4M, animated GIF, and Annex-B H.264 with zero system FFmpeg libraries).

## Usage

```rust
use bevy::prelude::*;
use vut::VutPlugin;
use vut_audio::VutAudioPlugin;

fn setup(app: &mut App) {
    app.add_plugins((VutPlugin, VutAudioPlugin));
}
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](./LICENSE-MIT), [LICENSE-APACHE](./LICENSE-APACHE)).
