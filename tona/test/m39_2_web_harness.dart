/// Shared headless Web harness for the `M39.2` studio-integrity widget suites.
///
/// Records every Worker message, bridge command, and studio event a
/// [TonaStudioController] posts, optionally compiling through the real Rust FFI.
library;

import 'dart:convert';

import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

import 'headless_message_pipe_transport.dart';

class RecordingWebAudioDriver extends WebAudioDriver {
  final List<String> synthNotesTriggered = <String>[];
  final List<(String node, String param, double value)> liveParams =
      <(String, String, double)>[];

  @override
  void init() {}

  @override
  void loadScript(String script) {}

  @override
  void setBpm(double bpm) {}

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    synthNotesTriggered.add(noteName);
  }

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    liveParams.add((nodeName, paramName, value));
  }
}

final class FfiBackedWebTransport extends HeadlessMessagePipeTransport {
  FfiBackedWebTransport({required this.compilerBridge, super.onPostMessage});

  final TonaRustBridge compilerBridge;

  @override
  void postMessage(Object message) {
    final Map<String, Object?> msgMap =
        message is String
            ? ((jsonDecode(message) as Map<Object?, Object?>?)
                    ?.cast<String, Object?>() ??
                <String, Object?>{})
            : (message is Map
                ? message.cast<String, Object?>()
                : <String, Object?>{});
    if (compilerBridge.isNativeFfiBound &&
        msgMap['type'] == 'bridge_command' &&
        msgMap['request'] is Map) {
      final req =
          (msgMap['request'] as Map<Object?, Object?>).cast<String, dynamic>();
      final cmd = req['cmd'] as String?;
      if (cmd == 'load_script' || cmd == 'get_workspace_lens') {
        onPostMessage?.call(message);
        final resp = compilerBridge.executeNativeCommandSync(req);
        emitFromWorker(<String, Object?>{
          'type': 'bridge_response',
          'response': resp,
          'requestId': msgMap['requestId'],
        });
        return;
      }
    }
    super.postMessage(message);
  }
}

final class CapturedWebHarness {
  CapturedWebHarness({
    bool initialIsPlaying = false,
    bool compileWithFfi = false,
  }) {
    void recordMessage(Object msg) {
      final Map<String, Object?> map =
          msg is String
              ? (jsonDecode(msg) as Map<Object?, Object?>)
                  .cast<String, Object?>()
              : (msg as Map<Object?, Object?>).cast<String, Object?>();
      messages.add(map);
      if (map['type'] == 'bridge_command' && map['request'] is Map) {
        final req =
            (map['request'] as Map<Object?, Object?>).cast<String, Object?>();
        commands.add(req);
        if (req['cmd'] == 'dispatch_studio_event' && req['event'] is Map) {
          events.add(
            (req['event'] as Map<Object?, Object?>).cast<String, Object?>(),
          );
        }
      }
    }

    final compilerBridge = compileWithFfi ? TonaRustBridge.open() : null;
    final transport =
        compilerBridge != null
            ? FfiBackedWebTransport(
              compilerBridge: compilerBridge,
              onPostMessage: recordMessage,
            )
            : HeadlessMessagePipeTransport(onPostMessage: recordMessage);
    audioDriver = RecordingWebAudioDriver();
    controller = TonaStudioController(
      bridge: TonaRustBridge.open(
        explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
        serverBaseUrl: 'http://127.0.0.1:1',
      ),
      webBridge: StudioBridgeWeb(transport: transport),
      webAudioDriver: audioDriver,
      initialIsPlaying: initialIsPlaying,
    );
  }

  final List<Map<String, Object?>> messages = <Map<String, Object?>>[];
  final List<Map<String, Object?>> commands = <Map<String, Object?>>[];
  final List<Map<String, Object?>> events = <Map<String, Object?>>[];
  late final RecordingWebAudioDriver audioDriver;
  late final TonaStudioController controller;

  void clearLogs() {
    messages.clear();
    commands.clear();
    events.clear();
    audioDriver.liveParams.clear();
    audioDriver.synthNotesTriggered.clear();
  }
}
