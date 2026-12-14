import 'dart:typed_data';

import 'web_audio_driver.dart';

/// No-op stub for desktop and headless non-web platforms where audio is processed natively.
class WebAudioDriverStub
    implements
        WebAudioDriver,
        WebAudioDriverTelemetryProvider,
        WebAudioDriverNodeParameterSink {
  const WebAudioDriverStub();

  @override
  bool get usesLookaheadScheduler => false;

  @override
  void init() {}

  @override
  void resumeContext() {}

  @override
  bool get isContextSuspended => false;

  @override
  void loadScript(String source) {}

  @override
  void reloadScript(String source) {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {}

  @override
  void noteOff(String noteName) {}

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {}

  @override
  void previewInstrument(
    String slug, {
    String note = 'C4',
    double velocity = 0.85,
    double durationSec = 0.5,
  }) {}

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
  }) {}

  @override
  void syncSchedule(String scheduleJson) {}

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void seekToBeat(double beat) {}

  @override
  double? getAudioClockBeat() => null;

  @override
  String? getTelemetryJsonPayload() => null;

  String? getLatestTelemetryJson() => null;

  @override
  void setBpm(double bpm) {}

  @override
  void setLoop(double startBeat, double lengthBeats) {}

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {}

  @override
  void setMetronome(bool enabled, {double volumeDb = -6.0}) {}

  @override
  void setCalibrationTestTone(
    bool enabled, {
    double frequencyHz = 440.0,
    double levelDb = -12.0,
  }) {}

  @override
  void armAudioInput(
    bool armed, {
    String trackId = 'master',
    String? deviceId,
  }) {}

  @override
  void setInputRouting({
    required int channelCount,
    required String inputRoute,
    String trackRoutesJson = '',
  }) {}

  @override
  Set<String> get sessionMountedWasmPluginIds => const <String>{};

  @override
  bool isWasmPluginSessionMounted(String pluginId) => false;

  @override
  void markWasmPluginSessionMounted(String pluginId, {required bool mounted}) {}

  @override
  void startInputRecording(String trackId, double startBeat) {}

  @override
  void stopInputRecording({String trackId = 'master', double endBeat = 0.0}) {}

  @override
  void registerCustomSample(
    String sampleName,
    Uint8List wavBytes, {
    Float32List? interleavedPcm,
    int sampleRate = 44100,
    int channels = 1,
  }) {}

  @override
  Future<Uint8List?> decodeEncodedAudioToWav(Uint8List encodedBytes) async =>
      null;

  @override
  void setTrackSolo(String trackName, {required bool solo}) {}

  @override
  void setSelectedTrack(String trackName) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}

  @override
  void setMasterVolumeDb(double db) {}

  @override
  void setSynthParams({
    required double attackMs,
    required double decayMs,
    required double sustain,
    required double releaseMs,
    required double drive,
    required double reverbMix,
  }) {}

  @override
  void setPunchInFx(
    String fxName, {
    required bool active,
    double intensity = 0.75,
  }) {}

  @override
  Future<String?> setSessionRecordingArmed(bool armed) async => null;

  @override
  List<double> getSamplePeaks(String sampleName) => const <double>[];

  @override
  List<int>? getSampleWavBytes(String sampleName) => null;

  @override
  void pickAndUploadAudioFile(
    void Function(String fileName, double durationSec, List<double> peaks)
    onLoaded,
  ) {}

  @override
  WebAudioBackendMode getAudioBackendMode() => WebAudioBackendMode.native;

  @override
  WebGpuComputeDiagnostics getWebGpuComputeDiagnostics() =>
      WebGpuComputeDiagnostics.nativeDesktop;

  @override
  Future<WebGpuComputeDiagnostics> probeWebGpuCompute() async =>
      WebGpuComputeDiagnostics.nativeDesktop;
}

WebAudioDriver getPlatformWebAudioDriver() => const WebAudioDriverStub();
