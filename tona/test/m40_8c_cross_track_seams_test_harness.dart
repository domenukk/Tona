import 'dart:async';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

/// Builds a deterministic 16-bit mono RIFF/WAVE binary payload.
Uint8List buildPcm16MonoWav({
  int sampleRate = 44100,
  required int frames,
  int amplitude = 18000,
}) {
  final dataBytes = frames * 2;
  final bd = ByteData(44 + dataBytes);
  const riff = <int>[0x52, 0x49, 0x46, 0x46];
  const wave = <int>[0x57, 0x41, 0x56, 0x45];
  const fmt = <int>[0x66, 0x6D, 0x74, 0x20];
  const data = <int>[0x64, 0x61, 0x74, 0x61];
  for (int i = 0; i < 4; i++) {
    bd.setUint8(i, riff[i]);
    bd.setUint8(8 + i, wave[i]);
    bd.setUint8(12 + i, fmt[i]);
    bd.setUint8(36 + i, data[i]);
  }
  bd.setUint32(4, 36 + dataBytes, Endian.little);
  bd.setUint32(16, 16, Endian.little);
  bd.setUint16(20, 1, Endian.little);
  bd.setUint16(22, 1, Endian.little);
  bd.setUint32(24, sampleRate, Endian.little);
  bd.setUint32(28, sampleRate * 2, Endian.little);
  bd.setUint16(32, 2, Endian.little);
  bd.setUint16(34, 16, Endian.little);
  bd.setUint32(40, dataBytes, Endian.little);
  for (int i = 0; i < frames; i++) {
    final s = (amplitude * math.sin(2.0 * math.pi * 220.0 * i / sampleRate))
        .round()
        .clamp(-32767, 32767);
    bd.setInt16(44 + i * 2, s, Endian.little);
  }
  return bd.buffer.asUint8List();
}

/// Builds a valid Format-0 Standard MIDI File (`.mid`) with C4 -> E4 -> G4 notes.
Uint8List buildMinimalSmfBytes() {
  const trackEvents = <int>[
    // Delta=0, NoteOn ch0 C4 (60) vel=100
    0x00, 0x90, 0x3C, 0x64,
    // Delta=120, NoteOff ch0 C4
    0x78, 0x80, 0x3C, 0x00,
    // Delta=0, NoteOn ch0 E4 (64) vel=96
    0x00, 0x90, 0x40, 0x60,
    // Delta=120, NoteOff ch0 E4
    0x78, 0x80, 0x40, 0x00,
    // Delta=0, NoteOn ch0 G4 (67) vel=104
    0x00, 0x90, 0x43, 0x68,
    // Delta=120, NoteOff ch0 G4
    0x78, 0x80, 0x43, 0x00,
    // Delta=0, End of Track meta event
    0x00, 0xFF, 0x2F, 0x00,
  ];
  return Uint8List.fromList(<int>[
    // MThd, length=6, format=0, ntrks=1, division=480 TPQ
    0x4D, 0x54, 0x68, 0x64, 0x00, 0x00, 0x00, 0x06,
    0x00, 0x00, 0x00, 0x01, 0x01, 0xE0,
    // MTrk, length
    0x4D, 0x54, 0x72, 0x6B,
    0x00, 0x00, 0x00, trackEvents.length,
    ...trackEvents,
  ]);
}

/// Minimal valid self-contained WebAssembly DSP module exporting `memory`, `process`,
/// `init`, and `set_param`.
Uint8List buildValidWasmPluginBytes() => Uint8List.fromList(const <int>[
  0x00,
  0x61,
  0x73,
  0x6D,
  0x01,
  0x00,
  0x00,
  0x00,
  0x01,
  0x12,
  0x03,
  0x60,
  0x05,
  0x7F,
  0x7F,
  0x7F,
  0x7F,
  0x7F,
  0x00,
  0x60,
  0x01,
  0x7D,
  0x00,
  0x60,
  0x02,
  0x7F,
  0x7D,
  0x00,
  0x03,
  0x04,
  0x03,
  0x00,
  0x01,
  0x02,
  0x05,
  0x03,
  0x01,
  0x00,
  0x01,
  0x07,
  0x27,
  0x04,
  0x06,
  0x6D,
  0x65,
  0x6D,
  0x6F,
  0x72,
  0x79,
  0x02,
  0x00,
  0x07,
  0x70,
  0x72,
  0x6F,
  0x63,
  0x65,
  0x73,
  0x73,
  0x00,
  0x00,
  0x04,
  0x69,
  0x6E,
  0x69,
  0x74,
  0x00,
  0x01,
  0x09,
  0x73,
  0x65,
  0x74,
  0x5F,
  0x70,
  0x61,
  0x72,
  0x61,
  0x6D,
  0x00,
  0x02,
  0x0A,
  0x0A,
  0x03,
  0x02,
  0x00,
  0x0B,
  0x02,
  0x00,
  0x0B,
  0x02,
  0x00,
  0x0B,
]);

typedef RecordedInputRoutingCall =
    ({int channelCount, String inputRoute, String trackRoutesJson});

final class ProbeWebAudioDriver extends WebAudioDriver {
  final List<RecordedInputRoutingCall> routingCalls =
      <RecordedInputRoutingCall>[];
  final Map<String, Uint8List> sampleBytes = <String, Uint8List>{};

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

  @override
  void setInputRouting({
    required int channelCount,
    required String inputRoute,
    String trackRoutesJson = '',
  }) {
    routingCalls.add((
      channelCount: channelCount,
      inputRoute: inputRoute,
      trackRoutesJson: trackRoutesJson,
    ));
  }

  @override
  void registerCustomSample(
    String sampleName,
    Uint8List wavBytes, {
    Float32List? interleavedPcm,
    int sampleRate = 44100,
    int channels = 1,
  }) {
    if (sampleName.isNotEmpty && wavBytes.isNotEmpty) {
      sampleBytes[sampleName] = Uint8List.fromList(wavBytes);
    }
  }

  @override
  List<int>? getSampleWavBytes(String sampleName) => sampleBytes[sampleName];
}

final class InMemoryWorkerTransport implements WebWorkerTransport {
  InMemoryWorkerTransport({required this.onCommand});

  final Map<String, Object?> Function(Map<String, Object?> request) onCommand;
  final StreamController<Object?> _incoming =
      StreamController<Object?>.broadcast();
  final List<Map<String, Object?>> outbound = <Map<String, Object?>>[];
  final List<Map<String, Object?>> commands = <Map<String, Object?>>[];
  bool terminated = false;

  @override
  Stream<Object?> get onMessage => _incoming.stream;

  void emitWorkerMessage(Map<String, Object?> payload) {
    if (!terminated && !_incoming.isClosed) {
      _incoming.add(payload);
    }
  }

  @override
  void postMessage(Object message) {
    if (terminated || message is! Map<Object?, Object?>) return;
    final typed = <String, Object?>{
      for (final e in message.entries) e.key.toString(): e.value,
    };
    outbound.add(typed);
    if (typed['type'] == 'init') {
      scheduleMicrotask(() {
        emitWorkerMessage(const <String, Object?>{
          'type': 'wasm_ready',
          'hasWasm': true,
        });
      });
      return;
    }
    if (typed['type'] == 'bridge_command') {
      final reqId = typed['requestId']?.toString() ?? '';
      final rawReq = typed['request'];
      final req =
          rawReq is Map<Object?, Object?>
              ? <String, Object?>{
                for (final e in rawReq.entries) e.key.toString(): e.value,
              }
              : const <String, Object?>{};
      commands.add(req);
      final response = onCommand(req);
      scheduleMicrotask(() {
        emitWorkerMessage(<String, Object?>{
          'type': 'bridge_response',
          'requestId': reqId,
          'response': response,
        });
      });
    }
  }

  @override
  void terminate() {
    terminated = true;
    unawaited(_incoming.close());
  }
}

TonaStudioController makeNativeController({
  required Directory storageDir,
  String? script,
  WebAudioDriver? audioDriver,
}) {
  final bridge = TonaRustBridge.open(storageDirPath: storageDir.path);
  final controller = TonaStudioController(
    bridge: bridge,
    webAudioDriver: audioDriver ?? ProbeWebAudioDriver(),
  );
  if (script != null) {
    controller.loadScript(script);
  }
  return controller;
}

TonaStudioController makeWebWorkerController({
  required StudioBridgeWeb webBridge,
  WebAudioDriver? audioDriver,
}) => TonaStudioController(
  bridge: TonaRustBridge.open(explicitLibraryPath: 'nonexistent_web_only.so'),
  webBridge: webBridge,
  webAudioDriver: audioDriver ?? ProbeWebAudioDriver(),
);

void setViewport(WidgetTester tester, Size size) {
  tester.view.devicePixelRatio = 1.0;
  tester.view.physicalSize = size;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}
