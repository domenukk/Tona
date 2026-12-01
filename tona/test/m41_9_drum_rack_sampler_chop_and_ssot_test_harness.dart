import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

ByteData _allocRiffWav(
  Uint8List buf, {
  required int formatTag,
  required int channels,
  required int bitsPerSample,
  required int dataBytes,
  int sampleRate = 48000,
}) {
  final blockAlign = channels * (bitsPerSample ~/ 8);
  final bd = ByteData.sublistView(buf);
  buf.setRange(0, 4, const <int>[0x52, 0x49, 0x46, 0x46]); // 'RIFF'
  bd.setUint32(4, 36 + dataBytes, Endian.little);
  buf.setRange(8, 12, const <int>[0x57, 0x41, 0x56, 0x45]); // 'WAVE'
  buf.setRange(12, 16, const <int>[0x66, 0x6D, 0x74, 0x20]); // 'fmt '
  bd.setUint32(16, 16, Endian.little);
  bd.setUint16(20, formatTag, Endian.little);
  bd.setUint16(22, channels, Endian.little);
  bd.setUint32(24, sampleRate, Endian.little);
  bd.setUint32(28, sampleRate * blockAlign, Endian.little);
  bd.setUint16(32, blockAlign, Endian.little);
  bd.setUint16(34, bitsPerSample, Endian.little);
  buf.setRange(36, 40, const <int>[0x64, 0x61, 0x74, 0x61]); // 'data'
  bd.setUint32(40, dataBytes, Endian.little);
  return bd;
}

Uint8List encode16BitStereoRiffWav(List<double> left, List<double> right) {
  final frames = math.min(left.length, right.length);
  final total = Uint8List(44 + frames * 4);
  final bd = _allocRiffWav(
    total,
    formatTag: 1,
    channels: 2,
    bitsPerSample: 16,
    dataBytes: frames * 4,
  );
  for (int i = 0; i < frames; i++) {
    bd.setInt16(
      44 + i * 4,
      (left[i].clamp(-1.0, 1.0) * 32767.0).round().clamp(-32768, 32767),
      Endian.little,
    );
    bd.setInt16(
      44 + i * 4 + 2,
      (right[i].clamp(-1.0, 1.0) * 32767.0).round().clamp(-32768, 32767),
      Endian.little,
    );
  }
  return total;
}

Uint8List encode24BitMonoRiffWav(List<double> samples) {
  final total = Uint8List(44 + samples.length * 3);
  _allocRiffWav(
    total,
    formatTag: 1,
    channels: 1,
    bitsPerSample: 24,
    dataBytes: samples.length * 3,
  );
  for (int i = 0; i < samples.length; i++) {
    final s24 =
        (samples[i].clamp(-1.0, 1.0) * 8388607.0).round().clamp(
          -8388608,
          8388607,
        ) &
        0xFFFFFF;
    total[44 + i * 3] = s24 & 0xFF;
    total[44 + i * 3 + 1] = (s24 >> 8) & 0xFF;
    total[44 + i * 3 + 2] = (s24 >> 16) & 0xFF;
  }
  return total;
}

Uint8List encode32BitFloatMonoRiffWav(List<double> samples) {
  final total = Uint8List(44 + samples.length * 4);
  final bd = _allocRiffWav(
    total,
    formatTag: 3,
    channels: 1,
    bitsPerSample: 32,
    dataBytes: samples.length * 4,
  );
  for (int i = 0; i < samples.length; i++) {
    bd.setFloat32(44 + i * 4, samples[i], Endian.little);
  }
  return total;
}

class RecordingSilentWebAudioDriver extends WebAudioDriver {
  final List<String> legacyPlayDrumCalls = <String>[];
  final List<({String noteName, String? waveform, double velocity})>
  playSynthNoteCalls =
      <({String noteName, String? waveform, double velocity})>[];
  final List<({String nodeName, String paramName, double value})>
  nodeParamCalls = <({String nodeName, String paramName, double value})>[];

  @override
  void init() {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    playSynthNoteCalls.add((
      noteName: noteName,
      waveform: waveform,
      velocity: velocity,
    ));
  }

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {
    legacyPlayDrumCalls.add(drumType);
  }

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void setBpm(double bpm) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    nodeParamCalls.add((
      nodeName: nodeName,
      paramName: paramName,
      value: value,
    ));
  }
}

/// Real Rust-FFI-backed asynchronous [WebWorkerTransport] verifying Web Worker
/// `postMessage` round-trips when `controller.bridge.isNativeFfiBound == false` (`[R2-B2]`).
final class AsyncRealRustWorkerTransport implements WebWorkerTransport {
  AsyncRealRustWorkerTransport({required this.rustWorkerBridge});

  final TonaRustBridge rustWorkerBridge;
  Duration responseDelay = Duration.zero;
  final StreamController<Object?> _controller =
      StreamController<Object?>.broadcast();
  final List<Timer> _pendingTimers = <Timer>[];
  bool _terminated = false;
  String _projectId = 'default_project';

  @override
  Stream<Object?> get onMessage => _controller.stream;

  void _scheduleReply(void Function() emit) {
    if (responseDelay <= Duration.zero) {
      scheduleMicrotask(() {
        if (!_terminated) emit();
      });
      return;
    }
    late final Timer timer;
    timer = Timer(responseDelay, () {
      _pendingTimers.remove(timer);
      if (!_terminated) emit();
    });
    _pendingTimers.add(timer);
  }

  @override
  void postMessage(Object message) {
    if (_terminated) return;
    final Map<String, Object?> msgMap;
    if (message is String) {
      msgMap =
          (jsonDecode(message) as Map<String, Object?>?) ?? <String, Object?>{};
    } else if (message is Map<String, Object?>) {
      msgMap = message;
    } else if (message is Map) {
      msgMap = message.cast<String, Object?>();
    } else {
      return;
    }
    final type = msgMap['type'] as String?;
    final requestId = msgMap['requestId'];
    if (type == 'init') {
      _projectId = normalizeWebSessionProjectId(msgMap['projectId'] as String?);
      _controller.add(<String, Object?>{
        'type': 'wasm_ready',
        'projectId': _projectId,
        'hasWasm': true,
      });
      return;
    }
    if (type == 'bridge_command') {
      final rawReq = msgMap['request'];
      final reqMap =
          rawReq is Map<String, Object?>
              ? Map<String, dynamic>.from(rawReq)
              : (rawReq is Map
                  ? Map<String, dynamic>.from(rawReq.cast<String, Object?>())
                  : <String, dynamic>{});
      _scheduleReply(() {
        final resp = rustWorkerBridge.executeNativeCommandSync(reqMap);
        _controller.add(<String, Object?>{
          'type': 'bridge_response',
          'response': resp,
          'requestId': requestId,
        });
      });
      return;
    }
    if (type == 'client_envelope' || type == 'envelope') {
      _scheduleReply(() {
        _controller.add(<String, Object?>{
          'type': 'server_envelope',
          'envelope':
              const ServerEnvelopeStateDelta(
                delta: StateDelta(
                  rev: Rev(1),
                  lastAppliedClientSeq: ClientSeq(0),
                  changedSlices: <StudioSlice>[],
                ),
              ).toJson(),
          if (requestId != null) 'requestId': requestId,
        });
      });
      return;
    }
    if (type == 'save_project') {
      _scheduleReply(() {
        _controller.add(<String, Object?>{
          'type': 'save_complete',
          'success': true,
          if (requestId != null) 'requestId': requestId,
        });
      });
    }
  }

  @override
  void terminate() {
    _terminated = true;
    for (final timer in _pendingTimers) {
      timer.cancel();
    }
    _pendingTimers.clear();
    _controller.close();
  }
}

bool isBorderlessBox(BoxDecoration? deco) {
  if (deco == null || deco.border == null) return true;
  final b = deco.border;
  if (b is Border) {
    return b.top.color.a == 0.0 &&
        b.bottom.color.a == 0.0 &&
        b.left.color.a == 0.0 &&
        b.right.color.a == 0.0;
  }
  return false;
}

Future<
  ({TonaStudioController controller, RecordingSilentWebAudioDriver driver})
>
mountStudioApp(
  WidgetTester tester, {
  required String script,
  required StudioWorkbenchTab initialTab,
}) async {
  tester.view.physicalSize = const Size(1600, 1120);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });

  final dir = Directory.systemTemp.createTempSync('tona_m41_9_dart_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  final bridge = TonaRustBridge.open(storageDirPath: dir.path);
  expect(
    bridge.isNativeFfiBound,
    isTrue,
    reason: 'M41.9 requires real compiled Rust FFI (libtonalang.so)',
  );

  final driver = RecordingSilentWebAudioDriver();
  final controller = TonaStudioController(
    bridge: bridge,
    webAudioDriver: driver,
    initialScript: script,
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  controller.selectWorkbenchTab(initialTab);
  controller.dockingEngine.setLeftCollapsed(true);
  controller.dockingEngine.setRightCollapsed(true);
  await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
  await tester.pumpAndSettle();
  return (controller: controller, driver: driver);
}
