import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:tona/src/core/bridge/sample_waveform_decoder.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver_stub.dart';
import 'package:tona/src/core/models/studio_collab_models.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';
import 'package:tona/src/core/view_models/collab_view_model.dart';
import 'package:tona/src/core/view_models/preferences_view_model.dart';
import 'package:tona/src/features/arranger/sample_timeline_painters.dart'
    show ActiveCompSegment, CompTakeLane;
import 'package:tona/src/features/preferences/preferences_modal.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/center_arrangement_timeline.dart';
import 'package:tona/src/features/studio/hardware_device_rack_strip.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart'
    show TonaLiveStudioApp;
import 'package:tona/src/features/studio/timeline_comp_and_warp_extension.dart';

import 'test_font_loader.dart';

/// Builds a deterministic 16-bit mono RIFF/WAVE binary payload.
Uint8List _buildPcm16MonoWav({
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
Uint8List _buildMinimalSmfBytes() {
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
Uint8List _buildValidWasmPluginBytes() => Uint8List.fromList(const <int>[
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

typedef _RecordedInputRoutingCall =
    ({int channelCount, String inputRoute, String trackRoutesJson});

final class _ProbeWebAudioDriver extends WebAudioDriver {
  final List<_RecordedInputRoutingCall> routingCalls =
      <_RecordedInputRoutingCall>[];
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

final class _InMemoryWorkerTransport implements WebWorkerTransport {
  _InMemoryWorkerTransport({required this.onCommand});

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

TonaStudioController _makeNativeController({
  required Directory storageDir,
  String? script,
  WebAudioDriver? audioDriver,
}) {
  final bridge = TonaRustBridge.open(storageDirPath: storageDir.path);
  final controller = TonaStudioController(
    bridge: bridge,
    webAudioDriver: audioDriver ?? _ProbeWebAudioDriver(),
  );
  if (script != null) {
    controller.loadScript(script);
  }
  return controller;
}

TonaStudioController _makeWebWorkerController({
  required StudioBridgeWeb webBridge,
  WebAudioDriver? audioDriver,
}) => TonaStudioController(
  bridge: TonaRustBridge.open(explicitLibraryPath: 'nonexistent_web_only.so'),
  webBridge: webBridge,
  webAudioDriver: audioDriver ?? _ProbeWebAudioDriver(),
);

void _setViewport(WidgetTester tester, Size size) {
  tester.view.devicePixelRatio = 1.0;
  tester.view.physicalSize = size;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

void main() {
  setUpAll(() async => loadRealTestFonts());
  group('M40.8c — Cross-Track Seam Closure', () {
    test(
      '1. [P0-2] Dropping .mid files onto timeline appends tracks non-destructively with fileName',
      () async {
        final tempDir = Directory.systemTemp.createTempSync(
          'm40_8c_midi_drop_',
        );
        addTearDown(() {
          if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
        });
        const initialScript = '''bpm: 124
kick = Kick()
bass = PolySynth(cutoff: 420hz)
#intro 4bars {
  kick[x _ _ _ x _ _ _ x _ _ _ x _ _ _]
  bass[C2 _ _ _ G1 _ _ _]
}
song {
  #intro
}
''';
        final controller = _makeNativeController(
          storageDir: tempDir,
          script: initialScript,
        );
        addTearDown(controller.dispose);
        controller.collab.setSessionTitle('Keep My Groove');
        final smfBytes = _buildMinimalSmfBytes();

        await controller.placeDroppedAudioFilesOnTimeline(
          files: <OsDroppedAudioFile>[
            OsDroppedAudioFile(fileName: 'arp_hook.mid', bytes: smfBytes),
          ],
          dropBeat: 4.0,
        );

        // Existing tracks & section remain intact after .mid drop!
        expect(controller.sourceCode, contains('kick = Kick()'));
        expect(controller.sourceCode, contains('bass = PolySynth('));
        expect(controller.sourceCode, contains('#intro'));
        expect(controller.collab.sessionTitle, equals('Keep My Groove'));
        // Appended MIDI track & notes were added cleanly with zero compile errors.
        final tracksAfter = controller.getTrackIdentifiers();
        expect(tracksAfter, containsAll(const <String>['kick', 'bass']));
        expect(tracksAfter.length, greaterThanOrEqualTo(3));
        expect(
          controller.lens.diagnostics.where((d) => d.severity == 'error'),
          isEmpty,
        );

        // Also verify exact wire flags forwarded to Web worker import_midi_bytes.
        final transport = _InMemoryWorkerTransport(
          onCommand: (Map<String, Object?> req) {
            if (req['cmd'] == 'import_midi_bytes') {
              return <String, Object?>{
                'status': 'document_updated',
                'code': controller.sourceCode,
                'revision': 5,
              };
            }
            return const <String, Object?>{'status': 'ok'};
          },
        );
        final wb = StudioBridgeWeb(
          transport: transport,
          projectId: 'default_project',
        );
        final webCtrl = _makeWebWorkerController(webBridge: wb);
        addTearDown(webCtrl.dispose);

        await webCtrl.placeDroppedAudioFilesOnTimeline(
          files: <OsDroppedAudioFile>[
            OsDroppedAudioFile(fileName: 'arp_hook.mid', bytes: smfBytes),
          ],
          dropBeat: 0.0,
        );
        final midiCmds =
            transport.commands
                .where((c) => c['cmd'] == 'import_midi_bytes')
                .toList();
        expect(midiCmds, hasLength(1));
        expect(midiCmds.single['append'], isTrue);
        expect(midiCmds.single['mode'], equals('append'));
        expect(midiCmds.single['open_as_new_project'], isFalse);
        expect(midiCmds.single['file_path'], equals('arp_hook.mid'));
        final nestedEv = midiCmds.single['event'] as Map<Object?, Object?>;
        expect(nestedEv['append'], isTrue);
        expect(nestedEv['file_name'], equals('arp_hook.mid'));
      },
    );

    testWidgets(
      '2. [P0-1] Web DocumentUpdated ingests top-level & nested sample_cas_refs (1..N takes, freeze reconcile) & post-reload comp adopts canonical comp_path',
      (WidgetTester tester) async {
        _setViewport(tester, const Size(1280, 720));
        // Edge-case comp index parser & max-index scanner matrix.
        expect(
          parseTrackCompIndexFromPath('vox_comp10.wav', 'vox'),
          equals(10),
        );
        expect(
          parseTrackCompIndexFromPath('vox_2_comp3.wav', 'vox_2'),
          equals(3),
        );
        expect(parseTrackCompIndexFromPath('vox_2_comp3.wav', 'vox'), isNull);
        expect(
          parseTrackCompIndexFromPath('audio/comp/vox_comp12.wav', 'vox'),
          equals(12),
        );
        expect(
          parseTrackCompIndexFromPath('vox_comp_alt_comp2.wav', 'vox'),
          isNull,
        );
        expect(
          resolveMaxExistingCompIndex(
            cleanTrackIdent: 'vox',
            casPaths: const <String>[
              'vox_comp10.wav',
              'vox_2_comp3.wav',
              'vox_comp_alt_comp2.wav',
            ],
            source: 'bpm: 120\n',
            counter: 0,
          ),
          equals(10),
        );
        expect(
          resolveMaxExistingCompIndex(
            cleanTrackIdent: 'vox_2',
            casPaths: const <String>['vox_comp10.wav', 'vox_2_comp3.wav'],
            source: 'song {\n  vox 1 "audio/comp/vox_comp12.wav"\n}\n',
            counter: 0,
          ),
          equals(3),
        );
        expect(
          resolveMaxExistingCompIndex(
            cleanTrackIdent: 'vox',
            casPaths: const <String>[
              'vox_comp10.wav',
              'vox_2_comp3.wav',
              'vox_comp_alt_comp2.wav',
            ],
            source:
                'song {\n  vox 1 "audio/comp/vox_comp12.wav" dur: 2bars\n}\n',
            counter: 2,
          ),
          equals(12),
        );
        expect(
          resolveMaxExistingCompIndex(
            cleanTrackIdent: 'vox',
            casPaths: const <String>[
              'vox_2_comp3.wav',
              'vox_comp_alt_comp2.wav',
            ],
            source:
                'song {\n  vox_2 1 "vox_2_comp3.wav"\n  alt 1 "vox_comp_alt_comp2.wav"\n}\n',
            counter: 0,
          ),
          equals(0),
        );

        final shaTake1 = '1' * 64, shaTake2 = '2' * 64, shaTake3 = '3' * 64;
        final shaComp1 = 'a' * 64, shaComp3 = 'c' * 64, shaCustom = 'd' * 64;
        final shaRetiredFreeze = 'f' * 64;
        var failNextComp = false;

        String workerCode = '''bpm: 120
vox = Audio()
song {
  vox 1 "audio/rec/vox_comp1.wav" dur: 2bars
}
''';
        final capturedEvents = <Map<String, Object?>>[];
        final transport = _InMemoryWorkerTransport(
          onCommand: (Map<String, Object?> req) {
            final cmd = req['cmd']?.toString() ?? '';
            if (cmd == 'get_studio_state' || cmd == 'load_script') {
              return <String, Object?>{
                'status': 'document_updated',
                'code': workerCode,
                'source': workerCode,
                'revision': 3,
                'lens': const <String, Object?>{
                  'bpm': 120.0,
                  'instruments': <Map<String, Object?>>[
                    <String, Object?>{
                      'instrument_id': 'vox',
                      'module_type': 'Audio',
                    },
                  ],
                },
                'studio_state': <String, Object?>{
                  'metadata': <String, Object?>{
                    'sample_cas_refs': <String, String>{
                      'audio/rec/vox_take1.wav': shaTake1,
                      'audio/rec/vox_take2.wav': shaTake2,
                      'audio/rec/vox_comp1.wav': shaComp1,
                    },
                  },
                },
              };
            }
            if (cmd == 'dispatch_studio_event') {
              final rawEv = req['event'];
              final ev =
                  rawEv is Map<Object?, Object?>
                      ? <String, Object?>{
                        for (final e in rawEv.entries)
                          e.key.toString(): e.value,
                      }
                      : const <String, Object?>{};
              capturedEvents.add(ev);
              if (ev['event_kind'] == 'render_comp_takes') {
                if (failNextComp) {
                  failNextComp = false;
                  return const <String, Object?>{
                    'status': 'error',
                    'message': 'Take decode failed',
                  };
                }
                workerCode = '''bpm: 120
vox = Audio()
song {
  vox 1 "audio/rec/vox_comp3.wav" dur: 2bars
}
''';
                return <String, Object?>{
                  'status': 'document_updated',
                  'comp_path': 'audio/rec/vox_comp3.wav',
                  'code': workerCode,
                  'source': workerCode,
                  'revision': 9,
                  'sample_cas_refs': <String, String>{
                    'audio/rec/vox_take1.wav': shaTake1,
                    'audio/rec/vox_take2.wav': shaTake2,
                    'audio/rec/vox_take3.wav': shaTake3,
                    'audio/rec/vox_comp1.wav': shaComp1,
                    'audio/rec/vox_comp3.wav': shaComp3,
                  },
                };
              }
            }
            return const <String, Object?>{'status': 'ok'};
          },
        );
        final wb = StudioBridgeWeb(
          transport: transport,
          projectId: 'm408ccomp01',
        );
        final audioDriver = _ProbeWebAudioDriver();
        final controller = _makeWebWorkerController(
          webBridge: wb,
          audioDriver: audioDriver,
        );
        addTearDown(controller.dispose);
        controller.bindWebBridgeCollabSampleCasEvents();

        // Seed stale freeze ref + custom uploaded sample ref before reload hydration.
        controller.registerCollabSampleCasRef(
          'audio/freeze/lead_old.wav',
          shaRetiredFreeze,
        );
        controller.registerCollabSampleCasRef('custom_pad.wav', shaCustom);

        // Simulate post-reload get_studio_state returning nested studio_state.metadata.sample_cas_refs.
        await wb.executeCommand(const <String, Object?>{
          'cmd': 'get_studio_state',
        });
        await tester.pump();

        // Retired freeze path removed; custom sample ref + takes 1..2 + comp1 preserved!
        expect(
          controller.collabSampleCasRefs.containsKey(
            'audio/freeze/lead_old.wav',
          ),
          isFalse,
        );
        expect(
          controller.collabSampleCasRefs['custom_pad.wav'],
          equals(shaCustom),
        );
        expect(
          controller.collabSampleCasRefs['audio/rec/vox_take1.wav'],
          equals(shaTake1),
        );
        expect(
          controller.collabSampleCasRefs['audio/rec/vox_take2.wav'],
          equals(shaTake2),
        );
        expect(
          controller.collabSampleCasRefs['audio/rec/vox_comp1.wav'],
          equals(shaComp1),
        );

        // Empty sample_cas_refs: {} after unfreeze evicts audio/freeze/* while preserving custom & take refs!
        controller.registerCollabSampleCasRef(
          'audio/freeze/pad_stem.wav',
          shaRetiredFreeze,
        );
        expect(
          controller.collabSampleCasRefs.containsKey(
            'audio/freeze/pad_stem.wav',
          ),
          isTrue,
        );
        transport.emitWorkerMessage(const <String, Object?>{
          'type': 'server_envelope',
          'status': 'document_updated',
          'sample_cas_refs': <String, String>{},
        });
        await tester.pump();
        expect(
          controller.collabSampleCasRefs.containsKey(
            'audio/freeze/pad_stem.wav',
          ),
          isFalse,
        );
        expect(
          controller.collabSampleCasRefs['custom_pad.wav'],
          equals(shaCustom),
        );
        expect(
          controller.collabSampleCasRefs['audio/rec/vox_take1.wav'],
          equals(shaTake1),
        );

        // Emit live Web worker DocumentUpdated with top-level sample_cas_refs adding take 3.
        transport.emitWorkerMessage(<String, Object?>{
          'type': 'server_envelope',
          'status': 'document_updated',
          'sample_cas_refs': <String, String>{
            'audio/rec/vox_take1.wav': shaTake1,
            'audio/rec/vox_take2.wav': shaTake2,
            'audio/rec/vox_take3.wav': shaTake3,
            'audio/rec/vox_comp1.wav': shaComp1,
          },
        });
        await tester.pump();

        final takeLanes = controller.takeLanesForTrack('vox');
        expect(
          takeLanes.map((CompTakeLane l) => l.takeId).toList(),
          equals(const <String>['take1', 'take2', 'take3']),
        );

        // [R2-B1] Register WAV bytes on 'audio/rec/vox_take1.wav' & verify mounted CenterArrangementTimeline
        // take lanes resolve non-empty 96-bucket waveform peaks for take1 with 0 HTTP requests!
        ClipWaveformPyramidCache.clear();
        addTearDown(ClipWaveformPyramidCache.clear);
        await controller.registerSampleAsset(
          'audio/rec/vox_take1.wav',
          _buildPcm16MonoWav(frames: 4410, amplitude: 22000),
        );
        capturedEvents.clear();
        await wb.executeCommand(<String, Object?>{
          'cmd': 'load_script',
          'code': workerCode,
        });
        controller.loadScript(workerCode);
        await tester.pump();
        controller.selectInstrument('vox');
        final takeLaneHttpUris = <Uri>[];
        final takeLaneMockHttp = MockClient((http.Request req) async {
          takeLaneHttpUris.add(req.url);
          return http.Response('Not Found', 404);
        });
        await http.runWithClient(() async {
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 1200,
                  height: 600,
                  child: CenterArrangementTimeline(
                    controller: controller,
                    studioTheme: StudioThemeData.nordicObsidian,
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();
          await tester.tap(
            find.byKey(const Key('timeline_take_lanes_toggle_btn')),
          );
          await tester.pumpAndSettle();
        }, () => takeLaneMockHttp);
        expect(takeLaneHttpUris, isEmpty);
        expect(
          controller.resolveTakeSamplePath('vox', 'take1'),
          equals('audio/rec/vox_take1.wav'),
        );
        expect(
          find.byKey(const Key('timeline_take_lane_vox_take1')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('timeline_take_lane_vox_take2')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('timeline_take_lane_vox_take3')),
          findsOneWidget,
        );
        final take1Painter =
            tester
                    .widget<CustomPaint>(
                      find.descendant(
                        of: find.byKey(
                          const Key('timeline_take_lane_vox_take1'),
                        ),
                        matching: find.byType(CustomPaint),
                      ),
                    )
                    .painter!
                as TimelineTakeLanePainter;
        expect(take1Painter.peaks, hasLength(96));
        expect(take1Painter.peaks.any((double v) => v > 0.3), isTrue);

        // Post-reload comping: _compCounterByTrack starts at 0, while vox_comp1.wav already exists!
        final uploadedLogicalPaths = <String>[];
        controller.setCollabSampleSyncTransport(
          CollabSampleSyncTransport(
            uploadSampleBlob: ({
              required String sessionId,
              required String logicalPath,
              required Uint8List wavBytes,
              required String serverBaseUrl,
            }) async {
              uploadedLogicalPaths.add(logicalPath);
              return shaComp3;
            },
          ),
        );
        // Seed rendered bytes under canonical vox_comp3.wav so collab upload fires deterministically.
        audioDriver.registerCustomSample(
          'audio/rec/vox_comp3.wav',
          _buildPcm16MonoWav(frames: 4410),
        );

        controller.selectTakeCompSegment(
          trackId: 'vox',
          segment: const ActiveCompSegment(
            takeId: 'take1',
            startBeat: 0.0,
            endBeat: 4.0,
            sampleOffsetBeats: 0.0,
          ),
        );
        controller.selectTakeCompSegment(
          trackId: 'vox',
          segment: const ActiveCompSegment(
            takeId: 'take3',
            startBeat: 4.0,
            endBeat: 8.0,
            sampleOffsetBeats: 4.0,
          ),
        );
        await tester.pump();

        // status: 'error' from render_comp_takes MUST suppress collab publish, banner & counter burn!
        failNextComp = true;
        final failedComp = await controller.commitMultiTakeCompAsync(
          trackId: 'vox',
          crossfadeMs: 6.0,
        );
        await tester.pump();
        expect(failedComp, isNull);
        expect(uploadedLogicalPaths, isEmpty);
        expect(controller.errorMessage, contains('Take decode failed'));
        expect(
          controller.activeHoverInfo,
          isNot(contains('Committed multi-take comp')),
        );
        capturedEvents.clear();

        // Tap mounted timeline_commit_comp_btn_vox -> invokes commitMultiTakeCompAsync & adopts vox_comp3.wav!
        final commitBtn = find.byKey(const Key('timeline_commit_comp_btn_vox'));
        expect(commitBtn, findsOneWidget);
        await tester.tap(commitBtn);
        await tester.pumpAndSettle();

        final renderReq = capturedEvents.singleWhere(
          (e) => e['event_kind'] == 'render_comp_takes',
        );
        expect(renderReq['comp_path'], equals('audio/rec/vox_comp2.wav'));
        expect(
          uploadedLogicalPaths,
          equals(const <String>['audio/rec/vox_comp3.wav']),
        );
        expect(
          controller.collabSampleCasRefs['audio/rec/vox_comp3.wav'],
          equals(shaComp3),
        );
        expect(
          controller.activeHoverInfo,
          contains('Committed multi-take comp audio/rec/vox_comp3.wav'),
        );

        // Next comp advances cleanly past canonical vox_comp3.wav -> vox_comp4.wav!
        final nextFallback = controller.commitMultiTakeComp(trackId: 'vox');
        await tester.pump();
        expect(nextFallback, equals('audio/rec/vox_comp4.wav'));
      },
    );

    test(
      '3. [P1-1] Zero HTTP /samples/ 404 fetches on audio/consolidated/, audio/comp/, audio/silence_clip.wav, & solo CAS custom samples',
      () async {
        const localPaths = <String>[
          'audio/consolidated/lead_merged.wav',
          '/audio/consolidated/lead_merged.wav',
          'audio/comp/vox_comp1.wav',
          '/audio/comp/vox_comp1.wav',
          'audio/silence_clip.wav',
          '/audio/silence_clip.wav',
        ];
        for (final path in localPaths) {
          expect(
            isLocalCasOrRecordedSamplePath(path),
            isTrue,
            reason: '$path must be local CAS/recorded',
          );
          expect(
            SampleWaveformDecoder.resolveWebFetchUrl(path),
            isNull,
            reason: '$path must never hit /samples/',
          );
        }
        // [R2-B1] Bare non-file tokens like 'take1' return '' / null, while built-in audio extensions resolve cleanly.
        expect(resolveBuiltinSampleWebUrl('take1'), equals(''));
        expect(resolveBuiltinSampleWebUrl('take2'), equals(''));
        expect(SampleWaveformDecoder.resolveWebFetchUrl('take1'), isNull);
        expect(
          resolveBuiltinSampleWebUrl('amen.wav'),
          equals('/samples/amen.wav'),
        );
        for (final ext in const <String>[
          '.WAV',
          '.flac',
          '.ogg',
          '.mp3',
          '.aiff',
          '.aif',
          '.m4a',
        ]) {
          expect(
            resolveBuiltinSampleWebUrl('loop$ext'),
            equals('/samples/loop$ext'),
          );
        }
        expect(
          SampleWaveformDecoder.resolveWebFetchUrl('assets/samples/amen.wav'),
          equals('/samples/amen.wav'),
        );

        final soloCustomSha = '9' * 64;
        final transport = _InMemoryWorkerTransport(
          onCommand: (Map<String, Object?> req) {
            final cmd = req['cmd']?.toString() ?? '';
            if (cmd == 'load_custom_sample_wav') {
              return <String, Object?>{
                'status': 'sample_loaded',
                'sha256_hex': soloCustomSha,
              };
            }
            return const <String, Object?>{'status': 'ok'};
          },
        );
        final wb = StudioBridgeWeb(
          transport: transport,
          projectId: 'default_project',
        );
        final ctrl = _makeWebWorkerController(webBridge: wb);
        addTearDown(ctrl.dispose);
        expect(ctrl.hasActiveCollabSampleSyncSession, isFalse);

        // Drop a custom sample in SOLO mode: sha256_hex MUST be recorded in collabSampleCasRefs with ZERO remote uploads!
        final wavBytes = _buildPcm16MonoWav(frames: 4410);
        await ctrl.placeDroppedAudioFilesOnTimeline(
          files: <OsDroppedAudioFile>[
            OsDroppedAudioFile(fileName: 'solo_guitar.wav', bytes: wavBytes),
          ],
          dropBeat: 0.0,
        );
        expect(
          ctrl.collabSampleCasRefs['solo_guitar.wav'],
          equals(soloCustomSha),
        );
        expect(
          transport.outbound.where(
            (m) => m['type'] == 'upload_collab_sample_cas',
          ),
          isEmpty,
        );
        expect(ctrl.isLocalOrSessionCasSample('solo_guitar.wav'), isTrue);
        expect(
          ctrl.isLocalOrSessionCasSample('samples/solo_guitar.wav'),
          isTrue,
        );
        expect(ctrl.resolveSamplePyramidWebFetchUrl('solo_guitar.wav'), isNull);
        expect(
          ctrl.resolveSamplePyramidWebFetchUrl('samples/solo_guitar.wav'),
          isNull,
        );
        expect(
          ctrl.resolveSamplePyramidWebFetchUrl('audio/consolidated/stem1.wav'),
          isNull,
        );
        expect(
          ctrl.resolveSamplePyramidWebFetchUrl('audio/silence_clip.wav'),
          isNull,
        );
        expect(ctrl.resolveSamplePyramidWebFetchUrl('take1'), isNull);

        // Native loadScript inserts synthetic sha256(path) placeholders for string literals:
        // built-in samples MUST skip placeholder hashes and still resolve to '/samples/<name>'!
        final nativeDir = Directory.systemTemp.createTempSync(
          'm40_8c_builtin_',
        );
        addTearDown(() {
          if (nativeDir.existsSync()) nativeDir.deleteSync(recursive: true);
        });
        final nativeCtrl = _makeNativeController(storageDir: nativeDir);
        addTearDown(nativeCtrl.dispose);
        nativeCtrl.loadScript(
          'bpm: 120\ndrums = Sample("assets/samples/amen.wav")\n',
        );
        expect(
          nativeCtrl.resolveSamplePyramidWebFetchUrl('amen.wav'),
          equals('/samples/amen.wav'),
        );
        expect(
          nativeCtrl.resolveSamplePyramidWebFetchUrl('assets/samples/amen.wav'),
          equals('/samples/amen.wav'),
        );
        nativeCtrl.loadScript(
          'bpm: 120\nbrk = Sample("drum_break_120bpm.wav")\n',
        );
        expect(
          nativeCtrl.resolveSamplePyramidWebFetchUrl('drum_break_120bpm.wav'),
          equals('/samples/drum_break_120bpm.wav'),
        );

        // Intercept HTTP globally: pyramid placement + getWaveformPeaksForSample + fetchSampleWaveformPeaks -> 0 HTTP requests!
        final requestedUris = <Uri>[];
        final mockHttp = MockClient((http.Request req) async {
          requestedUris.add(req.url);
          return http.Response('Not Found', 404);
        });
        await http.runWithClient(() async {
          ctrl.placeBrowserSampleOnTimeline(
            samplePath: 'audio/consolidated/stem1.wav',
            dropBeat: 0.0,
          );
          ctrl.placeBrowserSampleOnTimeline(
            samplePath: 'audio/silence_clip.wav',
            dropBeat: 4.0,
          );
          ctrl.registerCollabSampleCasRef('uncached_custom.wav', 'e' * 64);
          ctrl.placeBrowserSampleOnTimeline(
            samplePath: 'uncached_custom.wav',
            dropBeat: 8.0,
          );
          expect(
            ctrl.getWaveformPeaksForSample('uncached_custom.wav'),
            isEmpty,
          );
          expect(ctrl.getWaveformPeaksForSample('take1'), isEmpty);
          expect(await SampleWaveformDecoder.decodePeaks('take1'), isEmpty);
          expect(
            await ctrl.fetchSampleWaveformPeaks('uncached_custom.wav'),
            isEmpty,
          );
          expect(ctrl.getWaveformPeaksForSample('solo_guitar.wav'), isNotEmpty);
          await Future<void>.delayed(const Duration(milliseconds: 20));
        }, () => mockHttp);
        expect(requestedUris, isEmpty);
      },
    );

    test(
      '4. [P1-2] PreferencesViewModel forwards multi-channel input routing to WebAudioDriver.setInputRouting on hydration and changes',
      () async {
        // Verify WebAudioDriverStub accepts setInputRouting cleanly.
        const WebAudioDriverStub().setInputRouting(
          channelCount: 4,
          inputRoute: '1/2',
          trackRoutesJson: '{"vox":"1"}',
        );

        final probeDriver = _ProbeWebAudioDriver();
        final prefsStore = StudioPreferencesStore();
        await prefsStore.updateDeviceConfig(
          prefsStore.deviceConfig.copyWith(
            inputChannelCount: 8,
            inputRoute: const StereoAudioInputRoute(3, 4),
            trackInputRoutes: const <String, AudioInputRoute>{
              'vox': MonoAudioInputRoute(2),
            },
          ),
        );

        final prefsVm = PreferencesViewModel(
          store: StudioStore(),
          dispatchIntent: (_, {clientSeq}) => true,
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
          preferencesStore: prefsStore,
          webAudioDriver: probeDriver,
        );
        addTearDown(prefsVm.dispose);

        // 1. Initial hydration forwards input routing immediately!
        expect(probeDriver.routingCalls, hasLength(1));
        expect(probeDriver.routingCalls.last.channelCount, equals(8));
        expect(probeDriver.routingCalls.last.inputRoute, equals('3/4'));
        expect(
          jsonDecode(probeDriver.routingCalls.last.trackRoutesJson),
          equals(const <String, Object?>{'vox': '2'}),
        );

        // 2. Changing inputChannelCount forwards updated routing.
        await prefsVm.configureAudioEngine(inputChannelCount: 16);
        expect(probeDriver.routingCalls.last.channelCount, equals(16));
        expect(probeDriver.routingCalls.last.inputRoute, equals('3/4'));

        // 3. Changing default inputRoute forwards updated routing.
        await prefsVm.configureAudioEngine(
          inputRoute: const MonoAudioInputRoute(5),
        );
        expect(probeDriver.routingCalls.last.channelCount, equals(16));
        expect(probeDriver.routingCalls.last.inputRoute, equals('5'));

        // 4. Changing per-track input routes forwards serialized JSON map.
        await prefsVm.configureAudioEngine(
          trackInputRoutes: const <String, AudioInputRoute>{
            'bass_di': MonoAudioInputRoute(1),
            'vox': StereoAudioInputRoute(7, 8),
          },
        );
        expect(
          jsonDecode(probeDriver.routingCalls.last.trackRoutesJson),
          equals(const <String, Object?>{'bass_di': '1', 'vox': '7/8'}),
        );
      },
    );

    test(
      '5. [P1-3] Share Session sends non-placeholder title on WS join & preserves custom title across placeholder session_state',
      () {
        expect(
          kPlaceholderSessionTitles,
          containsAll(const <String>[
            '',
            'Untitled Tona Session',
            'Untitled Vibe Session',
            'Live Studio Session',
            'Untitled Project',
          ]),
        );

        final collab = CollabViewModel(
          store: StudioStore(),
          dispatchIntent: (_, {clientSeq}) => true,
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
          localPeerId: 'peer_owner',
          localDisplayName: 'Owner',
          localColorHex: '#38BDF8',
        );
        addTearDown(collab.dispose);

        // Default placeholder title -> WS join omits `title`, and incoming non-empty title is adopted.
        collab.connectWebSocketSession(
          'sessplaceholder01',
          customWsBaseUrl: 'ws://127.0.0.1:1',
        );
        final placeholderJoin = collab.sentWsMessages.firstWhere(
          (m) => m['type'] == 'join',
        );
        expect(placeholderJoin.containsKey('title'), isFalse);

        // Set custom project title -> WS join includes exact trimmed `title`.
        collab.setSessionTitle('  Neon Horizon  ');
        expect(collab.sessionTitle, equals('Neon Horizon'));
        collab.connectWebSocketSession(
          'sesscustom02',
          customWsBaseUrl: 'ws://127.0.0.1:1',
        );
        final customJoin = collab.sentWsMessages.lastWhere(
          (m) => m['type'] == 'join',
        );
        expect(customJoin['title'], equals('Neon Horizon'));

        CollabSessionView buildSessionView(String title) => CollabSessionView(
          sessionHash: 'sesscustom02',
          shareUrlFragment: '#s=sesscustom02',
          title: title,
          source: 'bpm: 120\n',
          revision: 1,
          sha256Hex: '0' * 64,
          lens: TonaDocumentLens.empty,
          telemetry: RuntimeTelemetryFrame.idle,
          peers: const <PeerPresence>[],
          history: const <SessionRevisionEntry>[],
        );

        // Async server session_state with ANY placeholder title MUST NOT overwrite 'Neon Horizon'!
        for (final placeholder in kPlaceholderSessionTitles) {
          collab.handleCollabEvent(
            SessionStateBridgeEvent(buildSessionView(placeholder)),
          );
          expect(
            collab.sessionTitle,
            equals('Neon Horizon'),
            reason: 'Placeholder "$placeholder" overwrote custom session title',
          );
        }

        // Genuine non-placeholder remote session title IS adopted cleanly.
        collab.handleCollabEvent(
          SessionStateBridgeEvent(buildSessionView('Neon Horizon (Final Mix)')),
        );
        expect(collab.sessionTitle, equals('Neon Horizon (Final Mix)'));

        // Collaborator with placeholder local title 'Live Studio Session' joining a named room adopts 'Midnight Bassline'.
        final joiner = CollabViewModel(
          store: StudioStore(),
          dispatchIntent: (_, {clientSeq}) => true,
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
          localPeerId: 'peer_joiner',
          localDisplayName: 'Joiner',
          localColorHex: '#A78BFA',
        );
        addTearDown(joiner.dispose);
        joiner.setSessionTitle('Live Studio Session');
        expect(joiner.sessionTitle, equals('Live Studio Session'));
        joiner.connectWebSocketSession(
          'sessmidnight03',
          customWsBaseUrl: 'ws://127.0.0.1:1',
        );
        expect(
          joiner.sentWsMessages
              .lastWhere((m) => m['type'] == 'join')
              .containsKey('title'),
          isFalse,
        );
        joiner.handleCollabEvent(
          SessionStateBridgeEvent(buildSessionView('Midnight Bassline')),
        );
        expect(joiner.sessionTitle, equals('Midnight Bassline'));
      },
    );

    testWidgets(
      '6. [P1-7] Web PreferencesModal hides Buffer Size slider & marks post-reload unhydrated WASM plugins as Reload .wasm',
      (WidgetTester tester) async {
        _setViewport(tester, const Size(1280, 820));
        final tempDir = Directory.systemTemp.createTempSync('m40_8c_prefs_');
        addTearDown(() {
          if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
        });

        final session1Ctrl = _makeNativeController(storageDir: tempDir);
        addTearDown(session1Ctrl.dispose);
        final validWasm = _buildValidWasmPluginBytes();
        String pickedName = 'Warm Tape.wasm';

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: PreferencesModal(
                initialPreferences: session1Ctrl.preferences,
                onSavePreferences: (_) {},
                controller: session1Ctrl,
                isWebOverride: true,
                wasmPluginFileProvider:
                    () async => (name: pickedName, bytes: validWasm),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Buffer Size slider is gated OFF on Web!
        expect(find.text('Buffer Size'), findsNothing);

        // Load real .wasm bytes in active session -> shows 'Active', toggles to 'Bypassed' and back.
        await tester.ensureVisible(
          find.byKey(const Key('pref_load_wasm_plugin_btn')),
        );
        await tester.tap(find.byKey(const Key('pref_load_wasm_plugin_btn')));
        await tester.pumpAndSettle();
        expect(find.text(kWasmPluginStatusActive), findsOneWidget);
        expect(find.text(kWasmPluginStatusReload), findsNothing);

        await tester.tap(
          find.byKey(const Key('pref_toggle_wasm_plugin_wasm_1')),
        );
        await tester.pumpAndSettle();
        expect(find.text(kWasmPluginStatusBypassed), findsOneWidget);
        await tester.tap(
          find.byKey(const Key('pref_toggle_wasm_plugin_wasm_1')),
        );
        await tester.pumpAndSettle();
        expect(find.text(kWasmPluginStatusActive), findsOneWidget);

        // Load second plugin so both persist in preferences.json.
        pickedName = 'Room Verb.wasm';
        await tester.tap(find.byKey(const Key('pref_load_wasm_plugin_btn')));
        await tester.pumpAndSettle();
        expect(session1Ctrl.preferences.audio.loadedWasmPlugins, hasLength(2));

        // Simulate browser reload: fresh controller hydrated with persisted descriptors, 0 mounted .wasm bytes!
        final persistedPlugins =
            session1Ctrl.preferences.audio.loadedWasmPlugins;
        final tempDir2 = Directory.systemTemp.createTempSync('m40_8c_reload_');
        addTearDown(() {
          if (tempDir2.existsSync()) tempDir2.deleteSync(recursive: true);
        });
        final reloadedCtrl = _makeNativeController(storageDir: tempDir2);
        addTearDown(reloadedCtrl.dispose);
        await reloadedCtrl.preferencesVm.configureAudioEngine(
          loadedWasmPlugins: persistedPlugins,
        );
        expect(
          reloadedCtrl.preferencesVm.isWasmPluginSessionMounted('wasm_1'),
          isFalse,
        );
        expect(
          reloadedCtrl.preferencesVm.isWasmPluginSessionMounted('wasm_2'),
          isFalse,
        );

        pickedName = 'Warm Tape.wasm';
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: PreferencesModal(
                initialPreferences: reloadedCtrl.preferences,
                onSavePreferences: (_) {},
                controller: reloadedCtrl,
                isWebOverride: true,
                wasmPluginFileProvider:
                    () async => (name: pickedName, bytes: validWasm),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Reloaded descriptors MUST NOT display as 'Active' — both show 'Reload .wasm'!
        expect(find.text(kWasmPluginStatusActive), findsNothing);
        expect(find.text(kWasmPluginStatusReload), findsNWidgets(2));

        // 1-click re-load on wasm_1 mounts real .wasm bytes and transitions wasm_1 to 'Active'!
        await tester.ensureVisible(
          find.byKey(const Key('pref_toggle_wasm_plugin_wasm_1')),
        );
        await tester.tap(
          find.byKey(const Key('pref_toggle_wasm_plugin_wasm_1')),
        );
        await tester.pumpAndSettle();
        expect(
          reloadedCtrl.preferencesVm.isWasmPluginSessionMounted('wasm_1'),
          isTrue,
        );
        expect(find.text(kWasmPluginStatusActive), findsOneWidget);
        expect(find.text(kWasmPluginStatusReload), findsOneWidget);

        // 1-click remove on unhydrated wasm_2 (plus driver-mounted plugin) unmounts & deletes cleanly.
        reloadedCtrl.webAudio.markWasmPluginSessionMounted(
          'wasm_driver_only',
          mounted: true,
        );
        expect(
          reloadedCtrl.preferencesVm.sessionMountedWasmPluginIds,
          contains('wasm_driver_only'),
        );
        await tester.tap(
          find.byKey(const Key('pref_remove_wasm_plugin_wasm_2')),
        );
        await tester.pumpAndSettle();
        expect(
          reloadedCtrl.webAudio.isWasmPluginSessionMounted('wasm_driver_only'),
          isFalse,
        );
        expect(
          reloadedCtrl.preferences.audio.loadedWasmPlugins.map((p) => p.id),
          equals(const <String>['wasm_1']),
        );
        expect(find.text(kWasmPluginStatusReload), findsNothing);

        // Desktop PreferencesModal (`isWebOverride: false`) still displays Buffer Size slider.
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: PreferencesModal(
                initialPreferences: reloadedCtrl.preferences,
                onSavePreferences: (_) {},
                controller: reloadedCtrl,
                isWebOverride: false,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(find.text('Buffer Size'), findsOneWidget);
      },
    );

    testWidgets(
      '7. [P2-2] eq_band_shape_badge_* & clip_crossfade_handle_* expose >= 24x24 opaque hit targets & Linux CMake bundles libtona_studio_native.so',
      (WidgetTester tester) async {
        _setViewport(tester, const Size(1280, 760));
        final tempDir = Directory.systemTemp.createTempSync('m40_8c_hits_');
        addTearDown(() {
          if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
        });

        final wav = _buildPcm16MonoWav(frames: 44100 * 2);
        final controller = _makeNativeController(storageDir: tempDir);
        addTearDown(controller.dispose);
        await controller.registerSampleAsset('audio/rec/vox_left.wav', wav);
        await controller.registerSampleAsset('audio/rec/vox_right.wav', wav);
        controller.loadScript('''bpm: 120
lead = PolySynth(cutoff: 1.5khz).eq(low_freq: 100hz, low: 0db, mid_freq: 1000hz, mid: 2db, mid_q: 1.2, high_freq: 6khz, high: 0db)
vox = Audio()
#main 4bars {
  lead[C4 _ E4 _]
}
song {
  #main
  vox 1 "audio/rec/vox_left.wav" dur: 1bar name: "vox_left"
  vox 2 "audio/rec/vox_right.wav" dur: 1bar name: "vox_right"
}
''');
        controller.selectInstrument('lead');

        // 7a. Verify mounted EQ band shape badge >= 24x24 px with HitTestBehavior.opaque.
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1200,
                height: 220,
                child: HardwareDeviceRackStrip(
                  controller: controller,
                  studioTheme: StudioThemeData.nordicObsidian,
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final eqBadgeFinder = find.byWidgetPredicate((Widget w) {
          final k = w.key;
          return k is ValueKey<String> &&
              k.value.startsWith('eq_band_shape_badge_');
        });
        expect(eqBadgeFinder, findsOneWidget);
        final eqBadgeWidget = tester.widget<GestureDetector>(eqBadgeFinder);
        expect(eqBadgeWidget.behavior, equals(HitTestBehavior.opaque));
        final eqBadgeSize = tester.getSize(eqBadgeFinder);
        expect(eqBadgeSize.width, greaterThanOrEqualTo(24.0));
        expect(eqBadgeSize.height, greaterThanOrEqualTo(24.0));

        // Tapping the badge cycles the EQ band shape cleanly without errors.
        final codeBeforeTap = controller.sourceCode;
        await tester.tap(eqBadgeFinder);
        await tester.pumpAndSettle();
        expect(controller.sourceCode, isNot(equals(codeBeforeTap)));
        expect(
          controller.lens.diagnostics.where((d) => d.severity == 'error'),
          isEmpty,
        );

        // 7b. Verify mounted TonaLiveStudioApp + clip_crossfade_handle_* >= 24x24 px with HitTestBehavior.opaque.
        final voxClips = controller.clipsForTrack('vox');
        expect(voxClips, hasLength(2));
        final xfadeKey = Key(
          'clip_crossfade_handle_${voxClips[0].clipId}_${voxClips[1].clipId}',
        );
        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await tester.pumpAndSettle();

        final xfadeFinder = find.byKey(xfadeKey);
        expect(xfadeFinder, findsOneWidget);
        final xfadeWidget = tester.widget<GestureDetector>(xfadeFinder);
        expect(xfadeWidget.behavior, equals(HitTestBehavior.opaque));
        final xfadeSize = tester.getSize(xfadeFinder);
        expect(xfadeSize.width, greaterThanOrEqualTo(24.0));
        expect(xfadeSize.height, greaterThanOrEqualTo(24.0));

        // Dragging crossfade handle updates fade_out / fade_in in canonical .tona.
        await tester.drag(xfadeFinder, const Offset(28.0, 0.0));
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('fade_out:'));
        expect(controller.sourceCode, contains('fade_in:'));

        // 7c. Verify Linux CMakeLists.txt bundles both libtonalang.so & libtona_studio_native.so.
        final cmakeFile = File('linux/CMakeLists.txt');
        expect(cmakeFile.existsSync(), isTrue);
        final cmakeText = cmakeFile.readAsStringSync();
        expect(cmakeText, contains('libtonalang.so'));
        expect(cmakeText, contains('libtona_studio_native.so'));
        expect(cmakeText, contains('INSTALL_BUNDLE_LIB_DIR'));
      },
    );
  });
}
