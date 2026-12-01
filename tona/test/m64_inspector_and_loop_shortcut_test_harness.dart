import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

class SilentWebAudioDriver extends WebAudioDriver
    implements WebAudioDriverNodeParameterSink {
  final List<(String nodeName, String paramName, double value)>
  recordedNodeParamUpdates = <(String, String, double)>[];

  @override
  void init() {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {}

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {}

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void setBpm(double bpm) {}

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    recordedNodeParamUpdates.add((nodeName, paramName, value));
  }

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}
}

class TelemetryMockWebAudioDriver extends WebAudioDriver
    implements WebAudioDriverTelemetryProvider {
  TelemetryMockWebAudioDriver(this.telemetryJson);
  final String? telemetryJson;

  @override
  String? getTelemetryJsonPayload() => telemetryJson;

  String? getLatestTelemetryJson() => telemetryJson;

  @override
  void init() {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {}

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {}

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void setBpm(double bpm) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}
}

void configureDesktopViewport(WidgetTester tester) {
  tester.view.physicalSize = const Size(1600, 900);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}
