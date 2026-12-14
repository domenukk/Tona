import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'package:flutter/foundation.dart';

import 'web_audio_driver.dart';

@JS('TonbandBridge')
external TonbandBridgeJS? get _tonbandBridge;

@JS('window.TonbandBridge')
external TonbandBridgeJS? get _tonbandBridgeWindow;

TonbandBridgeJS? get _bridge => _tonbandBridge ?? _tonbandBridgeWindow;

@JS()
@staticInterop
class TonbandBridgeJS {}

extension TonbandBridgeJSExtension on TonbandBridgeJS {
  external void init();
  external void resumeContext();
  external JSBoolean isContextSuspended();
  external void loadScript(JSString source);
  external void loadCompiledGraph(JSString source, JSString compiledGraphJson);
  external void playNote(
    JSString noteName,
    JSNumber durationSec,
    JSString waveform,
    JSNumber velocity,
  );
  external void playDrum(JSString drumType, JSNumber velocity);
  external void previewInstrument(
    JSString slug,
    JSString note,
    JSNumber velocity,
    JSNumber durationSec,
  );
  external void playSampleSlice(
    JSString sampleName,
    JSNumber sliceIndex,
    JSNumber sliceCount,
    JSNumber startRatio,
    JSNumber endRatio,
    JSNumber durationSec,
    JSNumber pitchSemitones,
    JSNumber cutoffHz,
    JSNumber resonanceQ,
    JSNumber velocity,
    JSNumber repeatCount,
    JSBoolean isReversed,
    JSString filterType,
  );
  external void setSchedule(JSString scheduleJson);
  external void setPlaying(JSBoolean playing, JSNumber bpm);
  external void seekToBeat(JSNumber beat);
  external JSNumber getCurrentBeat();
  external void setBpm(JSNumber bpm);
  external void setLoop(JSNumber startBeat, JSNumber lengthBeats);
  external void setNodeParameter(
    JSString nodeName,
    JSString paramName,
    JSNumber value,
  );
  external void setTrackSolo(JSString trackName, JSBoolean solo);
  external void setSelectedTrack(JSString trackName);
  external void setMetronome(JSBoolean enabled, JSNumber volumeDb);
  external void setFilterCutoff(JSNumber hz);
  external void setResonance(JSNumber q);
  external void setMasterVolumeDb(JSNumber db);
  external void setSynthParams(
    JSNumber attackMs,
    JSNumber decayMs,
    JSNumber sustain,
    JSNumber releaseMs,
    JSNumber drive,
    JSNumber reverbMix,
  );
  external void setPunchInFx(
    JSString fxName,
    JSBoolean active,
    JSNumber intensity,
  );
  external JSPromise<JSString> setSessionRecordingArmed(JSBoolean armed);
  external JSString getSamplePeaksCsv(JSString sampleName);
  external JSUint8Array? getSampleWavBytes(JSString sampleName);
  external void pickAndUploadAudioFile(JSFunction onLoadedCallback);
  external JSString? getLatestTelemetryJson();
  external JSNumber getTelemetrySeq();
  external JSFloat32Array? getLatestTelemetryF32();
  external JSNumber getLatestCpuLoadPercent();
  external JSNumber getTelemetryManifestSeq();
  external JSString? getTelemetryManifestJson();
  external void armAudioInput(JSString trackId, JSBoolean armed);
  external void startInputRecording(JSString trackId, JSNumber startBeat);
  external void stopInputRecording(JSString trackId, JSNumber endBeat);
  external void noteOff(JSString noteName);
  external void cacheSampleWavBytes(JSString sampleName, JSUint8Array wavBytes);
  external void loadSamplePcm(
    JSString sampleName,
    JSFloat32Array interleavedPcm,
    JSNumber sampleRate,
    JSNumber channels,
  );
  external void loadCustomSampleWavBytes(
    JSString sampleName,
    JSUint8Array wavBytes,
  );
  external JSPromise<JSUint8Array> decodeEncodedAudioToWavBytes(
    JSUint8Array encodedBytes,
  );
}

/// Web implementation calling `TonbandBridge` via `dart:js_interop`.
class WebAudioDriverWeb
    implements
        WebAudioDriver,
        WebAudioDriverTelemetryProvider,
        WebAudioDriverBinaryTelemetryProvider,
        WebAudioDriverNodeParameterSink {
  const WebAudioDriverWeb();

  @override
  bool get usesLookaheadScheduler => true;

  @override
  void init() {
    try {
      _bridge?.init();
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] init error: $err');
    }
  }

  @override
  void resumeContext() {
    try {
      _bridge?.resumeContext();
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] resumeContext error: $err');
    }
  }

  @override
  bool get isContextSuspended {
    try {
      return _bridge?.isContextSuspended().toDart ?? false;
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] isContextSuspended error: $err');
      return false;
    }
  }

  @override
  void loadScript(String source) {
    try {
      _bridge?.loadScript(source.toJS);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] loadScript error: $err');
    }
  }

  @override
  void reloadScript(String source) {
    try {
      _bridge?.loadCompiledGraph(source.toJS, ''.toJS);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] reloadScript error: $err');
    }
  }

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    try {
      _bridge?.playNote(
        noteName.toJS,
        durationSec.toJS,
        waveform.toJS,
        velocity.toJS,
      );
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] playSynthNote($noteName) error: $err');
    }
  }

  @override
  void noteOff(String noteName) {
    try {
      _bridge?.noteOff(noteName.toJS);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] noteOff($noteName) error: $err');
    }
  }

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {
    try {
      _bridge?.playDrum(drumType.toJS, velocity.toJS);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] playDrum($drumType) error: $err');
    }
  }

  @override
  void previewInstrument(
    String slug, {
    String note = 'C4',
    double velocity = 0.85,
    double durationSec = 0.5,
  }) {
    final cleanSlug = slug.trim();
    if (cleanSlug.isEmpty) return;
    try {
      _bridge?.previewInstrument(
        cleanSlug.toJS,
        note.toJS,
        velocity.toJS,
        durationSec.toJS,
      );
    } on Object catch (err) {
      debugPrint(
        '[WebAudioDriverWeb] previewInstrument($cleanSlug) error: $err',
      );
    }
  }

  @override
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
  }) {
    try {
      _bridge?.playSampleSlice(
        sampleName.toJS,
        sliceIndex.toJS,
        sliceCount.toJS,
        startRatio.toJS,
        endRatio.toJS,
        durationSec.toJS,
        pitchSemitones.toJS,
        cutoffHz.toJS,
        resonanceQ.toJS,
        velocity.toJS,
        repeatCount.toJS,
        isReversed.toJS,
        filterType.toJS,
      );
    } on Object catch (err) {
      debugPrint(
        '[WebAudioDriverWeb] playSampleSlice($sampleName) error: $err',
      );
    }
  }

  @override
  void syncSchedule(String scheduleJson) {
    try {
      _bridge?.setSchedule(scheduleJson.toJS);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] syncSchedule error: $err');
    }
  }

  @override
  void setPlaying(bool playing, double bpm) {
    try {
      _bridge?.setPlaying(playing.toJS, bpm.toJS);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] setPlaying($playing, $bpm) error: $err');
    }
  }

  @override
  void seekToBeat(double beat) {
    try {
      _bridge?.seekToBeat(beat.toJS);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] seekToBeat($beat) error: $err');
    }
  }

  @override
  double? getAudioClockBeat() {
    try {
      final b = _bridge;
      if (b == null) return null;
      final val = b.getCurrentBeat().toDartDouble;
      return val.isFinite ? val : null;
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] getAudioClockBeat error: $err');
      return null;
    }
  }

  @override
  String? getTelemetryJsonPayload() => getLatestTelemetryJson();

  String? getLatestTelemetryJson() {
    try {
      return _bridge?.getLatestTelemetryJson()?.toDart;
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] getLatestTelemetryJson error: $err');
      return null;
    }
  }

  @override
  int getTelemetrySequence() {
    try {
      return _bridge?.getTelemetrySeq().toDartInt ?? 0;
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] getTelemetrySequence error: $err');
      return 0;
    }
  }

  @override
  Float32List? getTelemetryFloat32Payload() {
    try {
      return _bridge?.getLatestTelemetryF32()?.toDart;
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] getTelemetryFloat32Payload error: $err');
      return null;
    }
  }

  @override
  double getLatestCpuLoadPercent() {
    try {
      return _bridge?.getLatestCpuLoadPercent().toDartDouble ?? 0.0;
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] getLatestCpuLoadPercent error: $err');
      return 0.0;
    }
  }

  @override
  int getTelemetryManifestSequence() {
    try {
      return _bridge?.getTelemetryManifestSeq().toDartInt ?? 0;
    } on Object catch (err) {
      debugPrint(
        '[WebAudioDriverWeb] getTelemetryManifestSequence error: $err',
      );
      return 0;
    }
  }

  @override
  String? getTelemetryManifestJsonPayload() {
    try {
      return _bridge?.getTelemetryManifestJson()?.toDart;
    } on Object catch (err) {
      debugPrint(
        '[WebAudioDriverWeb] getTelemetryManifestJsonPayload error: $err',
      );
      return null;
    }
  }

  @override
  void setBpm(double bpm) {
    try {
      _bridge?.setBpm(bpm.toJS);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] setBpm($bpm) error: $err');
    }
  }

  @override
  void setLoop(double startBeat, double lengthBeats) {
    try {
      _bridge?.setLoop(startBeat.toJS, lengthBeats.toJS);
    } on Object catch (err) {
      debugPrint(
        '[WebAudioDriverWeb] setLoop($startBeat, $lengthBeats) error: $err',
      );
    }
  }

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    try {
      _bridge?.setNodeParameter(nodeName.toJS, paramName.toJS, value.toJS);
    } on Object catch (err) {
      debugPrint(
        '[WebAudioDriverWeb] setNodeParameter($nodeName, $paramName, $value) error: $err',
      );
    }
  }

  @override
  void setMetronome(bool enabled, {double volumeDb = -6.0}) {
    try {
      _bridge?.setMetronome(enabled.toJS, volumeDb.toJS);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] setMetronome($enabled) error: $err');
    }
  }

  @override
  void setTrackSolo(String trackName, {required bool solo}) {
    try {
      _bridge?.setTrackSolo(trackName.toJS, solo.toJS);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] setTrackSolo($trackName) error: $err');
    }
  }

  @override
  void setSelectedTrack(String trackName) {
    final clean = trackName.trim();
    if (clean.isEmpty) return;
    try {
      _bridge?.setSelectedTrack(clean.toJS);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] setSelectedTrack($clean) error: $err');
    }
  }

  @override
  void setFilterCutoff(double hz) {
    try {
      _bridge?.setFilterCutoff(hz.toJS);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] setFilterCutoff($hz) error: $err');
    }
  }

  @override
  void setResonance(double q) {
    try {
      _bridge?.setResonance(q.toJS);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] setResonance($q) error: $err');
    }
  }

  @override
  void setMasterVolumeDb(double db) {
    try {
      _bridge?.setMasterVolumeDb(db.toJS);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] setMasterVolumeDb($db) error: $err');
    }
  }

  @override
  void setSynthParams({
    required double attackMs,
    required double decayMs,
    required double sustain,
    required double releaseMs,
    required double drive,
    required double reverbMix,
  }) {
    try {
      _bridge?.setSynthParams(
        attackMs.toJS,
        decayMs.toJS,
        sustain.toJS,
        releaseMs.toJS,
        drive.toJS,
        reverbMix.toJS,
      );
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] setSynthParams error: $err');
    }
  }

  @override
  void setPunchInFx(
    String fxName, {
    required bool active,
    double intensity = 0.75,
  }) {
    try {
      _bridge?.setPunchInFx(fxName.toJS, active.toJS, intensity.toJS);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] setPunchInFx($fxName) error: $err');
    }
  }

  @override
  Future<String?> setSessionRecordingArmed(bool armed) async {
    try {
      final b = _bridge;
      if (b == null) return null;
      final jsObj = b as JSObject;
      if (!jsObj.hasProperty('setSessionRecordingArmed'.toJS).toDart) {
        return null;
      }
      final jsJson = await b.setSessionRecordingArmed(armed.toJS).toDart;
      final raw = jsJson.toDart.trim();
      return raw.isNotEmpty ? raw : null;
    } on Object catch (err) {
      debugPrint(
        '[WebAudioDriverWeb] setSessionRecordingArmed($armed) error: $err',
      );
      return null;
    }
  }

  @override
  List<double> getSamplePeaks(String sampleName) {
    try {
      final csv = _bridge?.getSamplePeaksCsv(sampleName.toJS).toDart ?? '';
      if (csv.isEmpty) return const <double>[];
      return csv
          .split(',')
          .map((String s) => double.tryParse(s) ?? 0.1)
          .toList(growable: false);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] getSamplePeaks($sampleName) error: $err');
      return const <double>[];
    }
  }

  @override
  List<int>? getSampleWavBytes(String sampleName) {
    try {
      final jsArr = _bridge?.getSampleWavBytes(sampleName.toJS);
      if (jsArr == null) return null;
      return jsArr.toDart;
    } on Object catch (err) {
      debugPrint(
        '[WebAudioDriverWeb] getSampleWavBytes($sampleName) error: $err',
      );
      return null;
    }
  }

  @override
  void pickAndUploadAudioFile(
    void Function(String fileName, double durationSec, List<double> peaks)
    onLoaded,
  ) {
    try {
      final jsCb =
          ((JSString name, JSNumber dur, JSString csv) {
            final peaks = csv.toDart
                .split(',')
                .where((String s) => s.isNotEmpty)
                .map((String s) => double.tryParse(s) ?? 0.1)
                .toList(growable: false);
            onLoaded(name.toDart, dur.toDartDouble, peaks);
          }).toJS;
      _bridge?.pickAndUploadAudioFile(jsCb);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] pickAndUploadAudioFile error: $err');
    }
  }

  @override
  void setCalibrationTestTone(
    bool enabled, {
    double frequencyHz = 440.0,
    double levelDb = -12.0,
  }) {
    try {
      final b = _bridge as JSObject?;
      if (b != null && b.hasProperty('setCalibrationTestTone'.toJS).toDart) {
        b.callMethodVarArgs<JSAny?>('setCalibrationTestTone'.toJS, <JSAny?>[
          enabled.toJS,
          frequencyHz.toJS,
          levelDb.toJS,
        ]);
      }
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] setCalibrationTestTone error: $err');
    }
  }

  static final Set<String> _browserSessionMountedPluginIds = <String>{};
  static const String _kSetInputRoutingMethod = 'setInputRouting';

  /// Arms or disarms live microphone / line input via `navigator.mediaDevices.getUserMedia`
  /// routed into `AudioWorkletNode` (`M5.4`, `M25.4`).
  @override
  void armAudioInput(
    bool armed, {
    String trackId = 'master',
    String? deviceId,
  }) {
    try {
      final b = _bridge as JSObject?;
      if (b != null && b.hasProperty('armAudioInput'.toJS).toDart) {
        b.callMethodVarArgs<JSAny?>('armAudioInput'.toJS, <JSAny?>[
          trackId.toJS,
          armed.toJS,
          if (deviceId != null) deviceId.toJS,
        ]);
      }
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] armAudioInput($trackId) error: $err');
    }
  }

  /// Forwards multi-channel input routing to `window.TonbandBridge.setInputRouting` (`M40.8c`).
  @override
  void setInputRouting({
    required int channelCount,
    required String inputRoute,
    String trackRoutesJson = '',
  }) {
    try {
      final b = _bridge as JSObject?;
      if (b != null && b.hasProperty(_kSetInputRoutingMethod.toJS).toDart) {
        b.callMethodVarArgs<JSAny?>(_kSetInputRoutingMethod.toJS, <JSAny?>[
          channelCount.toJS,
          inputRoute.toJS,
          trackRoutesJson.toJS,
        ]);
      }
    } on Object catch (err) {
      debugPrint(
        '[WebAudioDriverWeb] setInputRouting($channelCount, $inputRoute) error: $err',
      );
    }
  }

  @override
  Set<String> get sessionMountedWasmPluginIds =>
      Set<String>.unmodifiable(_browserSessionMountedPluginIds);

  @override
  bool isWasmPluginSessionMounted(String pluginId) =>
      _browserSessionMountedPluginIds.contains(pluginId.trim());

  @override
  void markWasmPluginSessionMounted(String pluginId, {required bool mounted}) {
    final clean = pluginId.trim();
    if (clean.isEmpty) return;
    if (mounted) {
      _browserSessionMountedPluginIds.add(clean);
    } else {
      _browserSessionMountedPluginIds.remove(clean);
    }
  }

  /// Starts capturing live audio input in the `AudioWorkletNode` at [startBeat] (`M5.4`, `M25.4`).
  @override
  void startInputRecording(String trackId, double startBeat) {
    try {
      final b = _bridge as JSObject?;
      if (b != null && b.hasProperty('startInputRecording'.toJS).toDart) {
        b.callMethodVarArgs<JSAny?>('startInputRecording'.toJS, <JSAny?>[
          trackId.toJS,
          startBeat.toJS,
        ]);
      }
    } on Object catch (err) {
      debugPrint(
        '[WebAudioDriverWeb] startInputRecording($trackId) error: $err',
      );
    }
  }

  /// Stops capturing live audio input in the `AudioWorkletNode` at [endBeat] (`M5.4`, `M25.4`).
  @override
  void stopInputRecording({String trackId = 'master', double endBeat = 0.0}) {
    try {
      final b = _bridge as JSObject?;
      if (b != null && b.hasProperty('stopInputRecording'.toJS).toDart) {
        b.callMethodVarArgs<JSAny?>('stopInputRecording'.toJS, <JSAny?>[
          trackId.toJS,
          endBeat.toJS,
        ]);
      }
    } on Object catch (err) {
      debugPrint(
        '[WebAudioDriverWeb] stopInputRecording($trackId) error: $err',
      );
    }
  }

  @override
  void registerCustomSample(
    String sampleName,
    Uint8List wavBytes, {
    Float32List? interleavedPcm,
    int sampleRate = 44100,
    int channels = 1,
  }) {
    try {
      final b = _bridge;
      if (b == null) return;
      final jsName = sampleName.toJS;
      final jsWav = wavBytes.toJS;
      if (interleavedPcm != null && interleavedPcm.isNotEmpty) {
        if (wavBytes.isNotEmpty) {
          b.cacheSampleWavBytes(jsName, jsWav);
        }
        b.loadSamplePcm(
          jsName,
          interleavedPcm.toJS,
          sampleRate.toJS,
          channels.toJS,
        );
      } else if (wavBytes.isNotEmpty) {
        b.loadCustomSampleWavBytes(jsName, jsWav);
      }
    } on Object catch (err) {
      debugPrint(
        '[WebAudioDriverWeb] registerCustomSample($sampleName) error: $err',
      );
    }
  }

  static const String _kGetAudioHealthStatsMethod = 'getAudioHealthStats';
  static const String _kGetWebGpuStatusMethod = 'getWebGpuStatus';
  static const String _kProbeWebGpuComputeMethod = 'probeWebGpuCompute';

  static String? _readJsStringProp(JSObject obj, String key) {
    final prop = obj.getProperty<JSAny?>(key.toJS);
    if (prop != null && prop.isA<JSString>()) {
      return (prop as JSString).toDart;
    }
    return null;
  }

  static bool _readJsBoolProp(JSObject obj, String key) {
    final prop = obj.getProperty<JSAny?>(key.toJS);
    if (prop != null && prop.isA<JSBoolean>()) {
      return (prop as JSBoolean).toDart;
    }
    return false;
  }

  static int _readJsIntProp(JSObject obj, String key) {
    final prop = obj.getProperty<JSAny?>(key.toJS);
    if (prop != null && prop.isA<JSNumber>()) {
      final val = (prop as JSNumber).toDartDouble;
      return val.isFinite && val > 0 ? val.round() : 0;
    }
    return 0;
  }

  static WebGpuComputeDiagnostics _parseWebGpuJsStatus(JSAny? raw) {
    if (raw == null || !raw.isA<JSObject>()) {
      return WebGpuComputeDiagnostics.unavailable(
        reason: 'TonbandBridge returned non-object WebGPU status',
      );
    }
    final obj = raw as JSObject;
    return WebGpuComputeDiagnostics.fromJson(<String, Object?>{
      'backend': _readJsStringProp(obj, 'backend'),
      'supported': _readJsBoolProp(obj, 'supported'),
      'available': _readJsBoolProp(obj, 'available'),
      'adapterName': _readJsStringProp(obj, 'adapterName') ?? '',
      'architecture': _readJsStringProp(obj, 'architecture') ?? '',
      'maxStorageBufferBindingSize': _readJsIntProp(
        obj,
        'maxStorageBufferBindingSize',
      ),
      'maxComputeInvocationsPerWorkgroup': _readJsIntProp(
        obj,
        'maxComputeInvocationsPerWorkgroup',
      ),
      'reason': _readJsStringProp(obj, 'reason'),
    });
  }

  @override
  WebAudioBackendMode getAudioBackendMode() {
    try {
      final b = _bridge as JSObject?;
      if (b == null ||
          !b.hasProperty(_kGetAudioHealthStatsMethod.toJS).toDart) {
        return WebAudioBackendMode.uninitialized;
      }
      final rawStats = b.callMethod<JSAny?>(_kGetAudioHealthStatsMethod.toJS);
      if (rawStats == null || !rawStats.isA<JSObject>()) {
        return WebAudioBackendMode.uninitialized;
      }
      return WebAudioBackendMode.fromWire(
        _readJsStringProp(rawStats as JSObject, 'audioBackendMode'),
      );
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] getAudioBackendMode error: $err');
      return WebAudioBackendMode.uninitialized;
    }
  }

  @override
  WebGpuComputeDiagnostics getWebGpuComputeDiagnostics() {
    try {
      final b = _bridge as JSObject?;
      if (b == null || !b.hasProperty(_kGetWebGpuStatusMethod.toJS).toDart) {
        return WebGpuComputeDiagnostics.unavailable(
          reason: 'TonbandBridge.getWebGpuStatus unavailable',
        );
      }
      final rawStatus = b.callMethod<JSAny?>(_kGetWebGpuStatusMethod.toJS);
      return _parseWebGpuJsStatus(rawStatus);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] getWebGpuComputeDiagnostics error: $err');
      return WebGpuComputeDiagnostics.unavailable(
        reason: 'WebGPU status query failed: $err',
      );
    }
  }

  @override
  Future<WebGpuComputeDiagnostics> probeWebGpuCompute() async {
    try {
      final b = _bridge as JSObject?;
      if (b == null || !b.hasProperty(_kProbeWebGpuComputeMethod.toJS).toDart) {
        return WebGpuComputeDiagnostics.unavailable(
          reason: 'TonbandBridge.probeWebGpuCompute unavailable',
        );
      }
      final rawPromise = b.callMethod<JSPromise<JSAny?>>(
        _kProbeWebGpuComputeMethod.toJS,
      );
      final resolved = await rawPromise.toDart;
      return _parseWebGpuJsStatus(resolved);
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] probeWebGpuCompute error: $err');
      return WebGpuComputeDiagnostics.unavailable(
        reason: 'WebGPU compute probe failed: $err',
      );
    }
  }

  @override
  Future<Uint8List?> decodeEncodedAudioToWav(Uint8List encodedBytes) async {
    if (encodedBytes.isEmpty) return null;
    try {
      final b = _bridge;
      if (b == null) return null;
      final jsObj = b as JSObject;
      if (!jsObj.hasProperty('decodeEncodedAudioToWavBytes'.toJS).toDart) {
        return null;
      }
      final jsWav =
          await b.decodeEncodedAudioToWavBytes(encodedBytes.toJS).toDart;
      final wav = jsWav.toDart;
      return wav.isNotEmpty ? wav : null;
    } on Object catch (err) {
      debugPrint('[WebAudioDriverWeb] decodeEncodedAudioToWav error: $err');
      return null;
    }
  }
}

WebAudioDriver getPlatformWebAudioDriver() => const WebAudioDriverWeb();
