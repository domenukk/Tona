import 'package:flutter/foundation.dart';

import 'dart:convert';
import 'dart:math' as math;

import '../../models/studio_models.dart';
import '../../models/web_runtime_diagnostics.dart';
import 'web_audio_driver_stub.dart'
    if (dart.library.js_interop) 'web_audio_driver_web.dart';

export '../../models/web_runtime_diagnostics.dart';

part 'web_audio_step_sequencer_part.dart';

/// Per-clip gain and mute window on an arrangement track (`Track AR.6`).
class SequencerClipWindow {
  const SequencerClipWindow({
    required this.startBeat,
    required this.endBeat,
    this.gainDb = 0.0,
    this.isMuted = false,
  });

  final double startBeat;
  final double endBeat;
  final double gainDb;
  final bool isMuted;
}

/// Per-track mix, pan, mute, solo, and clip-window state consumed by [WebAudioStepSequencer].
class SequencerTrackMixState {
  const SequencerTrackMixState({
    this.volumeDb = 0.0,
    this.pan = 0.0,
    this.isMuted = false,
    this.isSoloed = false,
    this.clipWindows = const <SequencerClipWindow>[],
  });

  final double volumeDb;
  final double pan;
  final bool isMuted;
  final bool isSoloed;
  final List<SequencerClipWindow> clipWindows;
}

/// Platform-agnostic interface for in-browser AudioWorklet sound synthesis
/// via Rust `tonband_wasm` (`WasmAudioRuntime`), hardware-locked lookahead scheduling,
/// and DSP parameter updates (`Track AU.1`, `M1.2`).
abstract class WebAudioDriver {
  /// True when the underlying driver runs via AudioWorklet (`TonaRustAudioWorkletProcessor`)
  /// with Rust DSP execution (`tonband_wasm`).
  bool get usesLookaheadScheduler => false;

  void init();

  void resumeContext() {}

  bool get isContextSuspended => false;

  /// Hot-reloads the active Tona source code into the WebAssembly runtime
  /// inside the AudioWorklet thread without re-instantiating the audio context.
  void loadScript(String source) {}
  void reloadScript(String source) => loadScript(source);

  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  });

  /// Releases a currently sounding preview/audition note on the Web AudioWorklet (`M39.1`).
  void noteOff(String noteName) {}

  void playDrum(String drumType, {double velocity = 0.85});

  /// Triggers a dedicated non-mutating Browser Instrument/Drum preview voice (`M41.10b`).
  void previewInstrument(
    String slug, {
    String note = 'C4',
    double velocity = 0.85,
    double durationSec = 0.5,
  }) {}

  void playSampleSlice(
    String sampleName, {
    required int sliceIndex,
    int sliceCount = 16,
    double startRatio = 0.0,
    double endRatio = 1.0,
    double durationSec = 0.25,
    double pitchSemitones = 0.0,
    double cutoffHz = 6500.0,
    double resonanceQ = 1.5,
    double velocity = 0.90,
    int repeatCount = 1,
    bool isReversed = false,
    String filterType = 'lowpass',
  }) {}

  void syncSchedule(String scheduleJson) {}

  void setPlaying(bool playing, double bpm);

  void seekToBeat(double beat) {}

  /// Queries the authoritative musical beat from the hardware `AudioContext.currentTime`
  /// when running in Web Audio lookahead mode, or `null` on native/test drivers.
  double? getAudioClockBeat() => null;

  void setBpm(double bpm);

  void setLoop(double startBeat, double lengthBeats) {}

  void setNodeParameter(String nodeName, String paramName, double value) {
    if (paramName == 'cutoff') {
      setFilterCutoff(value);
    } else if (paramName == 'res' || paramName == 'resonance') {
      setResonance(value);
    }
  }

  void setMetronome(bool enabled, {double volumeDb = -6.0}) {}

  void setCalibrationTestTone(
    bool enabled, {
    double frequencyHz = 440.0,
    double levelDb = -12.0,
  }) {}

  void armAudioInput(
    bool armed, {
    String trackId = 'master',
    String? deviceId,
  }) {}

  /// Forwards multi-channel input routing (`channelCount`, `inputRoute`, and optional
  /// JSON-encoded per-track route map) to `window.TonbandBridge` (`M40.8c`).
  void setInputRouting({
    required int channelCount,
    required String inputRoute,
    String trackRoutesJson = '',
  }) {}

  final Set<String> _sessionMountedWasmPluginIds = <String>{};

  /// Plug-in IDs with live `.wasm` binaries mounted in the active runtime session (`M40.8c`).
  Set<String> get sessionMountedWasmPluginIds =>
      Set<String>.unmodifiable(_sessionMountedWasmPluginIds);

  /// Returns `true` when [pluginId] has live `.wasm` bytes mounted in this session (`M40.8c`).
  bool isWasmPluginSessionMounted(String pluginId) =>
      _sessionMountedWasmPluginIds.contains(pluginId.trim());

  /// Updates active-session `.wasm` mount tracking for [pluginId] (`M40.8c`).
  void markWasmPluginSessionMounted(String pluginId, {required bool mounted}) {
    final clean = pluginId.trim();
    if (clean.isEmpty) return;
    if (mounted) {
      _sessionMountedWasmPluginIds.add(clean);
    } else {
      _sessionMountedWasmPluginIds.remove(clean);
    }
  }

  void startInputRecording(String trackId, double startBeat) {}

  void stopInputRecording({String trackId = 'master', double endBeat = 0.0}) {}

  void registerCustomSample(
    String sampleName,
    Uint8List wavBytes, {
    Float32List? interleavedPcm,
    int sampleRate = 44100,
    int channels = 1,
  }) {}

  /// Decodes compressed browser audio (`.flac`, `.ogg`, `.mp3`, `.m4a`, `.aiff`) into
  /// canonical RIFF/WAVE bytes on Web, or returns `null` when native decoding applies (`M40.1`).
  Future<Uint8List?> decodeEncodedAudioToWav(Uint8List encodedBytes) async =>
      null;

  void setTrackSolo(String trackName, {required bool solo}) {}

  void setSelectedTrack(String trackName) {}

  void setFilterCutoff(double hz);

  void setResonance(double q);

  void setMasterVolumeDb(double db) {}

  void setSynthParams({
    required double attackMs,
    required double decayMs,
    required double sustain,
    required double releaseMs,
    required double drive,
    required double reverbMix,
  }) {}

  void setPunchInFx(
    String fxName, {
    required bool active,
    double intensity = 0.75,
  }) {}

  /// Arms (`true`) or disarms (`false`) live session recording in `tonband.ts`,
  /// resolving to the Rust `recordedSpansJson` array string on Web (`M40.5`).
  Future<String?> setSessionRecordingArmed(bool armed) async => null;

  List<double> getSamplePeaks(String sampleName) => const <double>[];

  List<int>? getSampleWavBytes(String sampleName) => null;

  void pickAndUploadAudioFile(
    void Function(String fileName, double durationSec, List<double> peaks)
    onLoaded,
  ) {}

  /// Returns the active audio backend mode reported by the runtime (`M41.14`).
  WebAudioBackendMode getAudioBackendMode() => WebAudioBackendMode.native;

  /// Returns the latest cached WebGPU compute adapter diagnostics without issuing a new probe (`M41.14`).
  WebGpuComputeDiagnostics getWebGpuComputeDiagnostics() =>
      WebGpuComputeDiagnostics.nativeDesktop;

  /// Probes WebGPU compute capabilities via `TonbandBridge.probeWebGpuCompute()` (`M41.14`).
  Future<WebGpuComputeDiagnostics> probeWebGpuCompute() async =>
      getWebGpuComputeDiagnostics();
}

/// Optional interface for audio drivers supporting per-node real-time DSP parameter updates.
abstract class WebAudioDriverNodeParameterSink {
  void setNodeParameter(String nodeName, String paramName, double value);
}

/// Per-node parameter update extension on [WebAudioDriver] allowing polymorphic dispatch.
extension WebAudioDriverNodeParameterExtension on WebAudioDriver {
  void setNodeParameter(String nodeName, String paramName, double value) {
    if (this case final WebAudioDriverNodeParameterSink sink) {
      sink.setNodeParameter(nodeName, paramName, value);
      return;
    }
    if (paramName == 'cutoff') {
      setFilterCutoff(value);
    } else if (paramName == 'res' || paramName == 'resonance') {
      setResonance(value);
    }
  }
}

/// Optional interface for audio drivers providing real telemetry from Rust AudioWorklet.
abstract class WebAudioDriverTelemetryProvider {
  String? getTelemetryJsonPayload();
}

/// Optional fast-path interface reading binary `Float32List` telemetry directly without JSON serialization.
abstract class WebAudioDriverBinaryTelemetryProvider {
  int getTelemetrySequence();
  Float32List? getTelemetryFloat32Payload();
  double getLatestCpuLoadPercent();
  int getTelemetryManifestSequence();
  String? getTelemetryManifestJsonPayload();
}

/// Telemetry query extension on [WebAudioDriver] allowing polymorphic telemetry access.
extension WebAudioDriverTelemetryExtension on WebAudioDriver {
  /// Returns the latest serialized JSON telemetry frame emitted by the Rust AudioWorklet,
  /// or `null` if not running in AudioWorklet mode or no telemetry has been posted yet.
  String? getLatestTelemetryJson() {
    if (this case final WebAudioDriverTelemetryProvider provider) {
      return provider.getTelemetryJsonPayload();
    }
    return null;
  }

  /// Returns [WebAudioDriverBinaryTelemetryProvider] when supported by the active driver.
  WebAudioDriverBinaryTelemetryProvider? get binaryTelemetryProvider {
    if (this case final WebAudioDriverBinaryTelemetryProvider provider) {
      return provider;
    }
    return null;
  }
}

/// Parses serialized telemetry JSON into a string-keyed map, returning null on error.
Map<String, dynamic>? parseTelemetryFrameJson(String? jsonString) {
  if (jsonString == null || jsonString.isEmpty) return null;
  try {
    final decoded = jsonDecode(jsonString);
    if (decoded is Map<String, dynamic>) return decoded;
    if (decoded is Map) return Map<String, dynamic>.from(decoded);
  } catch (e) {
    debugPrint('[parseTelemetryFrameJson] Malformed telemetry JSON: $e');
  }
  return null;
}

WebAudioDriver createWebAudioDriver() => getPlatformWebAudioDriver();

/// Composition-driven 16th-note step sequencer that compiles [TonaDocumentLens]
/// and [SampleChopLens] into hardware-locked lookahead schedules and dispatches
/// real drum, melodic, and sample slice events to [WebAudioDriver] / Rust AudioWorklet.
class WebAudioStepSequencer {
  int _lastTriggeredStep16 = -1;
  String? _lastScheduledSection;
  String _lastLoadedScript = '';
  Map<String, SequencerTrackMixState> _trackMixStates =
      const <String, SequencerTrackMixState>{};
  double _masterVolumeDb = 0.0;

  Map<String, SequencerTrackMixState> get trackMixStates => _trackMixStates;
  double get masterVolumeDb => _masterVolumeDb;
  String get lastLoadedScript => _lastLoadedScript;

  /// Updates the per-track mixer states and optional master bus volume in dB.
  void updateTrackMixStates(
    Map<String, SequencerTrackMixState> states, {
    double? masterVolumeDb,
  }) {
    _trackMixStates = Map<String, SequencerTrackMixState>.unmodifiable(states);
    if (masterVolumeDb != null && masterVolumeDb.isFinite) {
      _masterVolumeDb = masterVolumeDb.clamp(-60.0, 6.0);
    }
  }

  /// Resolves `(linearGain, pan, isMuted)` for [instrumentId] honoring track
  /// mute, solo exclusivity, arrangement clip mute/gain windows, and dB fader attenuation.
  (double gain, double pan, bool isMuted) resolveInstrumentMix(
    String instrumentId, {
    double? atBeat,
  }) {
    final anySoloed = _trackMixStates.values.any(
      (SequencerTrackMixState s) => s.isSoloed,
    );
    final state = _trackMixStates[instrumentId];
    final pan = (state?.pan ?? 0.0).clamp(-1.0, 1.0);
    if (state != null && state.isMuted) {
      return (0.0, pan, true);
    }
    if (anySoloed && !(state?.isSoloed ?? false)) {
      return (0.0, pan, true);
    }
    double clipGainOffsetDb = 0.0;
    if (state != null && state.clipWindows.isNotEmpty) {
      if (atBeat != null) {
        SequencerClipWindow? matchedWindow;
        for (final w in state.clipWindows) {
          if (atBeat >= w.startBeat && atBeat < w.endBeat) {
            matchedWindow = w;
            break;
          }
        }
        if (matchedWindow == null || matchedWindow.isMuted) {
          return (0.0, pan, true);
        }
        clipGainOffsetDb = matchedWindow.gainDb;
      } else {
        if (state.clipWindows.every((SequencerClipWindow w) => w.isMuted)) {
          return (0.0, pan, true);
        }
        for (final w in state.clipWindows) {
          if (!w.isMuted && w.gainDb.abs() > 1e-4) {
            clipGainOffsetDb = w.gainDb;
            break;
          }
        }
      }
    }
    final db = ((state?.volumeDb ?? 0.0) + clipGainOffsetDb).clamp(-48.0, 12.0);
    if (db <= -47.5) {
      return (0.0, pan, true);
    }
    final linearGain = math.pow(10.0, db / 20.0).toDouble();
    return (linearGain, pan, false);
  }

  /// Resets step tracking on transport play/stop/seek.
  void reset() {
    _lastTriggeredStep16 = -1;
  }

  /// Hot-reloads the compiled Tona source into [driver] (`WasmAudioRuntime`
  /// inside `tona_rust_worklet.js`) when the active script changes.
  void syncLiveAudioEngine(
    TonaDocumentLens lens,
    WebAudioDriver driver, {
    String? sourceCode,
    String? activeSection,
    List<SampleChopLens> sampleChops = const <SampleChopLens>[],
  }) {
    final resolvedScript = sourceCode?.trim() ?? '';
    if (resolvedScript.isNotEmpty && resolvedScript != _lastLoadedScript) {
      _lastLoadedScript = sourceCode!;
      driver.loadScript(sourceCode);
    }
  }

  /// Synchronizes BPM, filter parameters, Tona DSP graph source (`loadScript`),
  /// and the compiled 16th-note lookahead schedule from [lens] and [sampleChops] to [driver].
  void syncLensParameters(
    TonaDocumentLens lens,
    WebAudioDriver driver, {
    String? activeSection,
    List<SampleChopLens> sampleChops = const <SampleChopLens>[],
    String? sourceCode,
  }) {
    syncLiveAudioEngine(
      lens,
      driver,
      sourceCode: sourceCode,
      activeSection: activeSection,
      sampleChops: sampleChops,
    );
    if (lens.bpm > 20.0) {
      driver.setBpm(lens.bpm);
    }
    _lastScheduledSection = activeSection;
    if (driver.usesLookaheadScheduler) {
      driver.syncSchedule(
        buildLookaheadScheduleJson(
          lens,
          activeSection: activeSection,
          sampleChops: sampleChops,
        ),
      );
    }
  }

  /// Resolves the active melodic track identifier from [lens] or mixer state
  /// without any hardcoded track name fallback.
  String? resolveMelodicTrackId(TonaDocumentLens lens, int seqIndex) {
    if (seqIndex >= 0 && seqIndex < lens.melodicSequences.length) {
      return lens.melodicSequences[seqIndex].instrumentId;
    }
    if (lens.melodicSequences.isNotEmpty) {
      return lens.melodicSequences.first.instrumentId;
    }
    if (lens.instruments.isNotEmpty) {
      return lens.instruments.first.instrumentId;
    }
    if (_trackMixStates.isNotEmpty) {
      return _trackMixStates.keys.first;
    }
    return null;
  }

  /// Resolves the active drum track identifier from [lens] or mixer state
  /// without any hardcoded track name fallback.
  String? resolveDrumTrackId(TonaDocumentLens lens, int patternIndex) {
    if (patternIndex >= 0 && patternIndex < lens.drumPatterns.length) {
      return lens.drumPatterns[patternIndex].instrumentId;
    }
    if (lens.drumPatterns.isNotEmpty) {
      return lens.drumPatterns.first.instrumentId;
    }
    if (lens.instruments.isNotEmpty) {
      return lens.instruments.first.instrumentId;
    }
    if (_trackMixStates.isNotEmpty) {
      return _trackMixStates.keys.first;
    }
    return null;
  }

  /// Resolves the drum voice tag for [instrumentId] from [lens.inCodeValues] or name.
  String resolveDrumVoice(TonaDocumentLens lens, String instrumentId) {
    for (final val in lens.inCodeValues) {
      if (val.ownerId == instrumentId &&
          val.paramName == 'type' &&
          val.kind == InCodeTokenKind.symbolTag) {
        return val.tagValue;
      }
    }
    final lower = instrumentId.toLowerCase();
    if (lower.contains('kick') ||
        lower.contains('bd') ||
        lower.contains('sub')) {
      return 'kick';
    }
    if (lower.contains('snare') ||
        lower.contains('sd') ||
        lower.contains('rim')) {
      return 'snare';
    }
    if (lower.contains('clap') || lower.contains('cp')) {
      return 'clap';
    }
    if (lower.contains('ride')) {
      return 'ride';
    }
    if (lower.contains('open') ||
        lower.contains('hat_o') ||
        lower.contains('oh')) {
      return 'hat_open';
    }
    if (lower.contains('hat') || lower.contains('hh') || lower.contains('ch')) {
      return 'hat_closed';
    }
    if (lower.contains('perc') || lower.contains('tom')) {
      return 'perc';
    }
    return instrumentId;
  }

  /// Resolves the synth waveform for [instrumentId] from [lens.inCodeValues] or name.
  String resolveInstrumentWaveform(TonaDocumentLens lens, String instrumentId) {
    for (final val in lens.inCodeValues) {
      if (val.ownerId == instrumentId &&
          (val.paramName == 'waveform' || val.paramName == 'wave') &&
          val.kind == InCodeTokenKind.symbolTag) {
        return val.tagValue;
      }
    }
    final lower = instrumentId.toLowerCase();
    if (lower.contains('sub') || lower.contains('sine')) {
      return 'sine';
    }
    if (lower.contains('acid') ||
        lower.contains('square') ||
        lower.contains('pulse')) {
      return 'square';
    }
    return 'sawtooth';
  }

  bool _matchesActiveSection(
    TonaDocumentLens lens,
    String patternSection,
    String? activeSection,
  ) {
    final normPat = patternSection.replaceAll('#', '').trim().toLowerCase();
    if (normPat.isEmpty || normPat == 'global') {
      return true;
    }
    if (activeSection == null || activeSection.trim().isEmpty) {
      if (lens.sections.isNotEmpty) {
        final firstSec =
            lens.sections.first.name.replaceAll('#', '').trim().toLowerCase();
        return normPat == firstSec;
      }
      return true;
    }
    final normActive = activeSection.replaceAll('#', '').trim().toLowerCase();
    return normPat == normActive;
  }
}
