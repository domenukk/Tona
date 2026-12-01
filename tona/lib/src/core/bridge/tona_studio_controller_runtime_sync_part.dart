import '../models/studio_models.dart';
import 'tona_studio_controller.dart';
import 'web_audio/web_audio_driver.dart';

/// Runtime audio engine synchronization helpers for [TonaStudioController] (`Track AU.1`, `M1.2`).
///
/// Ensures that script evaluations, runtime state updates, and arrangement schedule changes
/// hot-reload the active Tona `.tona` source directly into [WebAudioDriver.loadScript]
/// (`WasmAudioRuntime` inside `tona_rust_worklet.js`) and synchronize the 16th-note
/// lookahead schedule without falling back to legacy JS oscillator recipes.
extension TonaStudioControllerRuntimeSync on TonaStudioController {
  /// Pushes the active [sourceCode] (or [scriptOverride]) and [lens] parameters into
  /// [webAudio] (`WebAudioDriver.loadScript` + `syncSchedule`).
  void syncLiveAudioEngine({
    String? scriptOverride,
    TonaDocumentLens? lensOverride,
    String? activeSectionOverride,
  }) {
    final resolvedCode =
        (scriptOverride != null && scriptOverride.trim().isNotEmpty)
            ? scriptOverride
            : sourceCode;
    final resolvedLens = lensOverride ?? lens;
    final resolvedSection = activeSectionOverride ?? telemetry.activeSection;

    if (resolvedCode.trim().isNotEmpty) {
      webAudio.loadScript(resolvedCode);
    }
    final sequencer = WebAudioStepSequencer();
    sequencer.syncLensParameters(
      resolvedLens,
      webAudio,
      activeSection: resolvedSection,
      sampleChops: sampleChops,
      sourceCode: resolvedCode,
    );
  }

  /// Applies an updated runtime state snapshot (`source`, `lens`, `bpm`, `isPlaying`)
  /// and synchronizes the live [webAudio] worklet engine.
  void applyRuntimeState({
    String? source,
    TonaDocumentLens? updatedLens,
    bool? playing,
    double? bpmOverride,
  }) {
    final resolvedCode =
        (source != null && source.trim().isNotEmpty) ? source : sourceCode;
    final resolvedLens = updatedLens ?? lens;
    final effectiveBpm =
        bpmOverride ?? (resolvedLens.bpm > 20.0 ? resolvedLens.bpm : bpm);

    syncLiveAudioEngine(
      scriptOverride: resolvedCode,
      lensOverride: resolvedLens,
    );
    if (effectiveBpm > 20.0) {
      webAudio.setBpm(effectiveBpm);
    }
    if (playing != null) {
      webAudio.setPlaying(playing, effectiveBpm);
    }
  }
}
