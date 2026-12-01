import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/docking_layout_engine.dart'
    show RightDockTab;
import 'package:tona/src/features/studio/live_studio_right_inspector.dart';

final class ProbeWebAudioDriver extends WebAudioDriver {
  final Map<String, Uint8List> sampleBytes = <String, Uint8List>{};
  int stopRecordingCalls = 0;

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

  @override
  void stopInputRecording({String? trackId, double? endBeat}) {
    stopRecordingCalls++;
  }
}

final class CountingStudioController extends TonaStudioController {
  CountingStudioController({
    required super.bridge,
    required super.initialScript,
    super.webAudioDriver,
  }) : super(initialIsPlaying: false);

  final List<StudioIntent> emittedIntents = <StudioIntent>[];
  final List<Map<String, Object?>> emittedEvents = <Map<String, Object?>>[];

  void resetCounts() {
    emittedIntents.clear();
    emittedEvents.clear();
  }

  int get totalBackendMutations => emittedIntents.length + emittedEvents.length;

  @override
  bool postIntent(StudioIntent intent, {ClientSeq? clientSeq}) {
    emittedIntents.add(intent);
    return super.postIntent(intent, clientSeq: clientSeq);
  }

  @override
  void dispatchStudioEvent(Map<String, Object?> rawEventPayload) {
    emittedEvents.add(Map<String, Object?>.from(rawEventPayload));
    super.dispatchStudioEvent(rawEventPayload);
  }
}

CountingStudioController openIsolatedM408fController(
  String initialScript, {
  WebAudioDriver? audioDriver,
}) {
  final dir = Directory.systemTemp.createTempSync('tona_m40_8f_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final ctrl = CountingStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialScript: initialScript,
    webAudioDriver: audioDriver ?? ProbeWebAudioDriver(),
  )..loadScript(initialScript);
  addTearDown(ctrl.dispose);
  return ctrl;
}

({
  TonaStudioController controller,
  StudioBridgeWeb webBridge,
  InMemoryWorkerTransport transport,
})
openWebOnlyM408fController(String initialScript) {
  final dir = Directory.systemTemp.createTempSync('tona_m40_8f_web_');
  final backingRust = TonaRustBridge.open(storageDirPath: dir.path);
  addTearDown(() {
    backingRust.dispose();
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final webTransport = InMemoryWorkerTransport(
    onCommand:
        (req) => backingRust.executeNativeCommandSync(
          Map<String, dynamic>.from(req),
        ),
  );
  final webBridge = StudioBridgeWeb(
    transport: webTransport,
    projectId: 'm408fb3web',
  );
  addTearDown(webBridge.dispose);
  final webCtrl = TonaStudioController(
    bridge: TonaRustBridge.open(
      explicitLibraryPath: 'nonexistent_web_only_m40_8f_b3.so',
    ),
    webBridge: webBridge,
    initialScript: initialScript,
    webAudioDriver: ProbeWebAudioDriver(),
  )..loadScript(initialScript);
  addTearDown(webCtrl.dispose);
  return (controller: webCtrl, webBridge: webBridge, transport: webTransport);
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

void setM408fViewport(WidgetTester tester, Size size) {
  tester.view.devicePixelRatio = 1.0;
  tester.view.physicalSize = size;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Widget wrapThemedM408f(TonaStudioController ctrl, Widget child) => MaterialApp(
  home: Scaffold(
    body: StudioThemeScope(
      theme: ctrl.themeManager.theme,
      themeManager: ctrl.themeManager,
      child: child,
    ),
  ),
);

Future<void> assertZeroMidDragSingleReleaseCommit(
  WidgetTester tester, {
  required CountingStudioController ctrl,
  required Finder target,
  required Offset step1,
  required Offset step2,
  int expectedReleaseIntentsAndEvents = 1,
}) async {
  expect(target, findsOneWidget);
  ctrl.resetCounts();
  final gesture = await tester.startGesture(tester.getCenter(target));
  await tester.pump();
  await gesture.moveBy(step1);
  await tester.pump();
  await gesture.moveBy(step2);
  await tester.pump();
  expect(
    ctrl.totalBackendMutations,
    equals(0),
    reason: 'Control $target must emit 0 backend commits mid-drag',
  );
  await gesture.up();
  await tester.pump();
  expect(
    ctrl.totalBackendMutations,
    equals(expectedReleaseIntentsAndEvents),
    reason: 'Control $target must commit once on pointer release',
  );
  await tester.pump(const Duration(milliseconds: 350));
}

Future<void> pumpInspectorContextM408f(
  WidgetTester tester,
  TonaStudioController ctrl,
  String contextName,
) async {
  await tester.pumpWidget(
    wrapThemedM408f(
      ctrl,
      SizedBox(
        width: 320.0,
        height: 1200.0,
        child: LiveStudioRightInspector(
          key: ValueKey<String>('m408f_insp_$contextName'),
          controller: ctrl,
          width: 320.0,
          initialTab: RightDockTab.inspector,
          initialInspectorContext: contextName,
        ),
      ),
    ),
  );
  await tester.pump();
}

Uint8List buildMinimalM408fWavBytes() {
  final bd = ByteData(48);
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
  bd.setUint32(4, 40, Endian.little);
  bd.setUint32(16, 16, Endian.little);
  bd.setUint16(20, 1, Endian.little);
  bd.setUint16(22, 1, Endian.little);
  bd.setUint32(24, 44100, Endian.little);
  bd.setUint32(28, 88200, Endian.little);
  bd.setUint16(32, 2, Endian.little);
  bd.setUint16(34, 16, Endian.little);
  bd.setUint32(40, 4, Endian.little);
  bd.setInt16(44, 8000, Endian.little);
  bd.setInt16(46, -8000, Endian.little);
  return bd.buffer.asUint8List();
}

const String kM408fMultiTrackSong = '''bpm: 124
meter: 4/4

kick = Drum(#kick, punch: 0.85)
lead = PolySynth(waveform: #saw, cutoff: 1400hz)
pad  = PolySynth(waveform: #triangle, cutoff: 2000hz)

#intro 4bars {
    kick [x _ _ _ x _ _ _]
    lead [C4 _ E4 _ G4 _ B4 _]
}

#drop 4bars {
    kick [x _ x _ x _ x _]
    lead [G4 _ B4 _ D5 _ F5 _]
    pad  [C3 _ _ _ G3 _ _ _]
}

song {
    #intro
    #drop
}
''';
