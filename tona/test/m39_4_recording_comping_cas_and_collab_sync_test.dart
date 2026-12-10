import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/arranger/sample_timeline_clip_view.dart';

import 'test_font_loader.dart';

class _InMemoryWebWorkerTransport implements WebWorkerTransport {
  final StreamController<Object?> _incoming =
      StreamController<Object?>.broadcast();
  final List<Object> sentMessages = <Object>[];

  void emitFromWorker(Map<String, Object?> msg) {
    _incoming.add(msg);
  }

  @override
  Stream<Object?> get onMessage => _incoming.stream;

  @override
  void postMessage(Object message) {
    sentMessages.add(message);
    if (message is Map<Object?, Object?> &&
        message['type'] == 'bridge_command') {
      final reqId = message['requestId'] as String?;
      _incoming.add(<String, Object?>{
        'type': 'bridge_response',
        'requestId': reqId,
        'response': <String, Object?>{'status': 'ok'},
      });
    }
  }

  @override
  void terminate() {
    unawaited(_incoming.close());
  }
}

class _RecordingProbeWebAudioDriver extends WebAudioDriver {
  final List<String> startRecCalls = <String>[];
  final List<String> stopRecCalls = <String>[];
  final List<(String, String, double)> nodeParams =
      <(String, String, double)>[];
  final Map<String, Uint8List> registeredSamples = <String, Uint8List>{};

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
  void setNodeParameter(String nodeName, String paramName, double value) {
    nodeParams.add((nodeName, paramName, value));
  }

  @override
  void startInputRecording(String trackId, double startBeat) {
    startRecCalls.add('$trackId@$startBeat');
  }

  @override
  void stopInputRecording({String trackId = 'master', double endBeat = 0.0}) {
    stopRecCalls.add('$trackId@$endBeat');
  }

  @override
  void registerCustomSample(
    String sampleName,
    Uint8List wavBytes, {
    Float32List? interleavedPcm,
    int sampleRate = 44100,
    int channels = 1,
  }) {
    registeredSamples[sampleName] = Uint8List.fromList(wavBytes);
  }

  @override
  List<int>? getSampleWavBytes(String sampleName) =>
      registeredSamples[sampleName];
}

TonaRustBridge _openTempBridge() {
  final dir = Directory.systemTemp.createTempSync('tona_m39_4_dart_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M39.4 Recording, Multi-Take Comping & #s=<hash> Collab Sample Sync', () {
    testWidgets(
      'single-dispatch recording start/stop and monochrome-at-rest header Monitor / Count-In / Auto-Punch / Latency Comp controls',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1600, 900);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final audioProbe = _RecordingProbeWebAudioDriver();
        final controller = TonaStudioController(
          bridge: _openTempBridge(),
          webAudioDriver: audioProbe,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. Header recording controls stay hidden at rest until enabled via More menu
        expect(
          find.byKey(const Key('top_bar_recording_controls')),
          findsNothing,
        );
        expect(controller.inputMonitoringEnabled, isFalse);
        expect(controller.recordCountInBars, equals(0));
        expect(controller.recordAutoPunchEnabled, isFalse);
        expect(controller.recordLatencyCompOffsetMs, equals(0.0));

        // 2. Open More menu -> toggle Input Monitor ON, revealing the top-bar recording cluster
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        final moreMonToggle = find.byKey(
          const Key('top_bar_more_monitor_toggle'),
        );
        expect(moreMonToggle, findsOneWidget);
        expect(
          find.byKey(const Key('top_bar_more_count_in_toggle')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('top_bar_more_auto_punch_toggle')),
          findsOneWidget,
        );
        await tester.ensureVisible(moreMonToggle);
        await tester.pumpAndSettle();
        await tester.tap(moreMonToggle);
        await tester.pumpAndSettle();
        expect(controller.inputMonitoringEnabled, isTrue);
        expect(
          audioProbe.nodeParams.contains(('master', 'input_monitoring', 1.0)),
          isTrue,
        );

        final monBtn = find.byKey(const Key('top_bar_record_monitor_button'));
        final countInBtn = find.byKey(
          const Key('top_bar_record_count_in_button'),
        );
        final punchBtn = find.byKey(
          const Key('top_bar_record_auto_punch_button'),
        );
        final latBtn = find.byKey(
          const Key('top_bar_record_latency_comp_button'),
        );
        expect(monBtn, findsOneWidget);
        expect(countInBtn, findsOneWidget);
        expect(punchBtn, findsOneWidget);

        await tester.tap(countInBtn);
        await tester.pump(const Duration(milliseconds: 350));
        expect(controller.recordCountInBars, equals(1));
        expect(
          find.descendant(of: countInBtn, matching: find.text('1B')),
          findsOneWidget,
        );
        await tester.tap(countInBtn);
        await tester.pump(const Duration(milliseconds: 350));
        expect(controller.recordCountInBars, equals(2));
        expect(
          find.descendant(of: countInBtn, matching: find.text('2B')),
          findsOneWidget,
        );

        await tester.tap(punchBtn);
        await tester.pump();
        expect(controller.recordAutoPunchEnabled, isTrue);
        expect(
          audioProbe.nodeParams.contains(('master', 'auto_punch', 1.0)),
          isTrue,
        );

        // Arm a track so the latency compensation offset control appears in the recording cluster
        controller.toggleTrackArm(
          controller.arrangementTrackStrips.first.trackId,
        );
        await tester.pump();
        expect(latBtn, findsOneWidget);
        await tester.tap(latBtn);
        await tester.pump();
        expect(controller.recordLatencyCompOffsetMs, equals(5.0));
        expect(find.text('+5ms'), findsOneWidget);

        // 3. Single-dispatch recording start/stop (no duplicate start/stop across header + controller)
        final recBtn = find.byKey(const Key('top_bar_record_button'));
        await tester.tap(recBtn);
        await tester.pump(const Duration(milliseconds: 350));
        expect(controller.isTakeRecordingActive, isTrue);

        // Duplicate start dispatch must be deduplicated cleanly
        controller.startTakeRecordingOnce();
        controller.dispatchStudioEvent(const <String, dynamic>{
          'event_kind': 'start_take_recording',
          'timestamp_ms': 1000,
        });
        final starts =
            controller.studioEventLog
                .where(
                  (Map<String, dynamic> e) =>
                      e['event_kind'] == 'start_take_recording',
                )
                .toList();
        expect(starts, hasLength(1));
        expect(audioProbe.startRecCalls, hasLength(1));
        expect(starts.first['input_monitoring'], isTrue);
        expect(starts.first['count_in_bars'], equals(2));
        expect(starts.first['auto_punch'], isTrue);
        expect(starts.first['latency_comp_offset_ms'], equals(5.0));

        // Stop once via header button; duplicate stop must be ignored
        await tester.tap(recBtn);
        await tester.pump(const Duration(milliseconds: 350));
        expect(controller.isTakeRecordingActive, isFalse);
        controller.stopTakeRecordingOnce();
        controller.dispatchStudioEvent(const <String, dynamic>{
          'event_kind': 'stop_take_recording',
          'timestamp_ms': 2000,
        });
        final stops =
            controller.studioEventLog
                .where(
                  (Map<String, dynamic> e) =>
                      e['event_kind'] == 'stop_take_recording',
                )
                .toList();
        expect(stops, hasLength(1));
        expect(audioProbe.stopRecCalls, hasLength(1));
      },
    );

    testWidgets(
      'multi-take comping lanes stage non-overlapping slices and commit 4ms equal-power crossfaded comp',
      (WidgetTester tester) async {
        final audioProbe = _RecordingProbeWebAudioDriver();
        final controller = TonaStudioController(
          bridge: _openTempBridge(),
          webAudioDriver: audioProbe,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        const clip = TimelineAudioClipData(
          clipId: 'vox_clip_1',
          trackId: 'vox',
          name: 'vox_take1.wav',
          startBeat: 0.0,
          lengthBeats: 12.0,
          color: Color(0xFF38BDF8),
          isStereo: true,
          leftChannelPeaks: <double>[0.2, 0.5, 0.7, 0.4],
          rightChannelPeaks: <double>[0.2, 0.5, 0.7, 0.4],
          sampleOffsetFrames: 0,
          sampleLengthFrames: 48000,
          warpMode: ClipWarpMode.complex,
          warpMarkers: <TimelineWarpMarker>[],
          pitchSemitones: 0.0,
          gainDb: 0.0,
          isReversed: false,
          isMuted: false,
          takeLanes: <CompTakeLane>[
            CompTakeLane(
              takeId: 'take1',
              label: 'Take 1',
              startBeat: 0.0,
              lengthBeats: 4.0,
              sampleOffsetBeats: 0.0,
            ),
            CompTakeLane(
              takeId: 'take2',
              label: 'Take 2',
              startBeat: 4.0,
              lengthBeats: 4.0,
              sampleOffsetBeats: 4.0,
            ),
            CompTakeLane(
              takeId: 'take3',
              label: 'Take 3',
              startBeat: 8.0,
              lengthBeats: 4.0,
              sampleOffsetBeats: 8.0,
            ),
          ],
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SingleChildScrollView(
                child: SizedBox(
                  width: 600.0,
                  height: 320.0,
                  child: Stack(
                    children: <Widget>[
                      SampleTimelineClipView(
                        clip: clip,
                        controller: controller,
                        pixelsPerBeat: 40.0,
                        height: 110.0,
                        isSelected: true,
                        isRazorToolActive: false,
                        onSelectClip: () {},
                        onClipMoved: (double _) {},
                        onClipSplit: (double _) {},
                        onWarpMarkerMoved: (String _, double _) {},
                        onClipTrimmed: (double _, double _) {},
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Expand Takes comping lanes
        await tester.tap(find.byKey(const Key('clip_takes_toggle_vox_clip_1')));
        await tester.pumpAndSettle();

        // Select Take 1, Take 2, Take 3 slices
        await tester.tap(find.byKey(const Key('comp_take_promote_take1')));
        await tester.pump();
        await tester.tap(find.byKey(const Key('comp_take_promote_take2')));
        await tester.pump();
        await tester.tap(find.byKey(const Key('comp_take_promote_take3')));
        await tester.pump();

        final staged = controller.activeCompSegmentsForTrack('vox');
        expect(staged, hasLength(3));
        expect(staged.map((ActiveCompSegment s) => s.takeId), <String>[
          'take1',
          'take2',
          'take3',
        ]);

        // Commit multi-take comp with 4ms equal-power crossfade
        await tester.tap(find.byKey(const Key('comp_takes_commit_vox_clip_1')));
        await tester.pump();

        final compEvents =
            controller.studioEventLog
                .where(
                  (Map<String, dynamic> e) =>
                      e['event_kind'] == 'render_comp_takes',
                )
                .toList();
        expect(compEvents, hasLength(1));
        expect(compEvents.first['track_id'], equals('vox'));
        expect(
          compEvents.first['comp_path'],
          equals('audio/rec/vox_comp1.wav'),
        );
        expect(compEvents.first['crossfade_ms'], equals(4.0));
        final segs = compEvents.first['segments'] as List<Object?>;
        expect(segs, hasLength(3));
      },
    );

    test(
      '#s=<hash> collaborator sample sync extracts Audio()/song {} paths, uploads binary CAS, fetches missing blobs, and dispatches RegisterSampleCasAsset',
      () async {
        final audioProbe = _RecordingProbeWebAudioDriver();
        final controller = TonaStudioController(
          bridge: _openTempBridge(),
          webAudioDriver: audioProbe,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        const script = '''
bpm: 124
vox = Audio("audio/rec/vox_intro.wav")
brk = Sample("breaks/think.wav")
song {
  marker 1 "Intro"
  vox 5 "audio/rec/vox_take1.wav" dur: 4bars name: "Verse Take"
  vox 9 "audio/rec/vox_take1.wav" dur: 4bars
}
''';
        expect(
          extractReferencedAudioPathsFromScript(script),
          equals(<String>[
            'audio/rec/vox_intro.wav',
            'breaks/think.wav',
            'audio/rec/vox_take1.wav',
          ]),
        );

        final uploadedCalls = <String>[];
        final fetchedCalls = <String>[];
        final sampleShaA = List<String>.filled(64, 'a').join();
        final sampleShaB = List<String>.filled(64, 'b').join();
        final sampleBytesA = Uint8List.fromList(<int>[
          82,
          73,
          70,
          70,
          36,
          0,
          0,
          0,
          87,
          65,
          86,
          69,
          1,
          2,
          3,
          4,
        ]);
        final sampleBytesB = Uint8List.fromList(<int>[
          82,
          73,
          70,
          70,
          40,
          0,
          0,
          0,
          87,
          65,
          86,
          69,
          9,
          8,
          7,
          6,
        ]);

        controller.setCollabSampleSyncTransport(
          CollabSampleSyncTransport(
            uploadSampleBlob: ({
              required String sessionId,
              required String logicalPath,
              required Uint8List wavBytes,
              required String serverBaseUrl,
            }) async {
              uploadedCalls.add('$sessionId:$logicalPath:${wavBytes.length}');
              return sampleShaA;
            },
            fetchCasBlob: ({
              required String sessionId,
              required String sha256Hex,
              required String serverBaseUrl,
            }) async {
              fetchedCalls.add('$sessionId:$sha256Hex');
              return sha256Hex == sampleShaB ? sampleBytesB : null;
            },
          ),
        );

        // 1. Publishing a local sample uploads it and dispatches RegisterSampleCasAsset
        final publishedSha = await controller.publishCollabSampleAsset(
          logicalPath: 'audio/rec/vox_take1.wav',
          wavBytes: sampleBytesA,
        );
        expect(publishedSha, equals(sampleShaA));
        expect(uploadedCalls, hasLength(1));
        expect(
          audioProbe.registeredSamples['audio/rec/vox_take1.wav'],
          equals(sampleBytesA),
        );
        expect(
          controller.studioEventLog.any(
            (Map<String, dynamic> e) =>
                e['event_kind'] == 'register_sample_cas_asset' &&
                e['logical_path'] == 'audio/rec/vox_take1.wav' &&
                e['sha256_hex'] == sampleShaA,
          ),
          isTrue,
        );

        // 2. Collaborator receives remote script referencing a sample not present locally ->
        // fetches GET /api/vibe/blobs/<sha256>, hydrates WebAudioDriver, and dispatches RegisterSampleCasAsset
        final hydratedCount = await controller.syncMissingCollabSamplesForSource(
          'vox = Audio()\nsong {\n  vox 1 "audio/rec/peer_take2.wav" dur: 4bars\n}\n',
          remoteSampleCasRefs: <String, String>{
            'audio/rec/peer_take2.wav': sampleShaB,
          },
        );
        expect(hydratedCount, equals(1));
        expect(fetchedCalls, hasLength(1));
        expect(fetchedCalls.first, endsWith(':$sampleShaB'));
        expect(
          audioProbe.registeredSamples['audio/rec/peer_take2.wav'],
          equals(sampleBytesB),
        );
        expect(
          controller.studioEventLog.any(
            (Map<String, dynamic> e) =>
                e['event_kind'] == 'register_sample_cas_asset' &&
                e['logical_path'] == 'audio/rec/peer_take2.wav' &&
                e['sha256_hex'] == sampleShaB,
          ),
          isTrue,
        );
      },
    );

    test(
      'StudioBridgeWeb worker CAS events, WS sample_cas_published, and importSampleBytes auto-publish wire end-to-end',
      () async {
        final workerTransport = _InMemoryWebWorkerTransport();
        final webBridge = StudioBridgeWeb(
          transport: workerTransport,
          projectId: 'collab_room_42',
        );
        final audioProbe = _RecordingProbeWebAudioDriver();
        final controller = TonaStudioController(
          bridge: _openTempBridge(),
          webBridge: webBridge,
          webAudioDriver: audioProbe,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        controller.bindWebBridgeCollabSampleCasEvents();

        // Real SHA-256 of `wavBytes` below (verified authoritatively by Rust CAS).
        const shaLocal =
            'f9cb442c5bbfefbe5143b3e4ab1954c808c815dfb5680b7dc77f157d9ec4ac5d';
        final shaRemote = List<String>.filled(64, 'e').join();
        final shaHydrated = List<String>.filled(64, 'f').join();
        final wavBytes = Uint8List.fromList(<int>[
          82,
          73,
          70,
          70,
          36,
          0,
          0,
          0,
          87,
          65,
          86,
          69,
          102,
          109,
          116,
          32,
          16,
          0,
          0,
          0,
          1,
          0,
          1,
          0,
          68,
          172,
          0,
          0,
          136,
          88,
          1,
          0,
          2,
          0,
          16,
          0,
          100,
          97,
          116,
          97,
          4,
          0,
          0,
          0,
          0,
          16,
          0,
          32,
        ]);
        final uploadedCalls = <String>[];
        final fetchedCalls = <String>[];

        controller.setCollabSampleSyncTransport(
          CollabSampleSyncTransport(
            uploadSampleBlob: ({
              required String sessionId,
              required String logicalPath,
              required Uint8List wavBytes,
              required String serverBaseUrl,
            }) async {
              uploadedCalls.add(logicalPath);
              return shaLocal;
            },
            fetchCasBlob: ({
              required String sessionId,
              required String sha256Hex,
              required String serverBaseUrl,
            }) async {
              fetchedCalls.add(sha256Hex);
              return sha256Hex == shaRemote ? wavBytes : null;
            },
          ),
        );

        // 1. importSampleBytes automatically calls publishCollabSampleAsset in active collab session
        final imported = await controller.importSampleBytes(
          'lead_hook.wav',
          wavBytes,
          spawnIfNone: false,
        );
        expect(imported, equals('lead_hook.wav'));
        expect(uploadedCalls, contains('lead_hook.wav'));
        expect(
          controller.collabSampleCasRefs['lead_hook.wav'],
          equals(shaLocal),
        );

        // 2. Worker `collab_sample_cas_uploaded` registers casRefsByPath
        workerTransport.emitFromWorker(<String, Object?>{
          'type': 'collab_sample_cas_uploaded',
          'logicalPath': 'audio/rec/vox_take7.wav',
          'sha256': shaHydrated,
          'byteLen': 48,
        });
        await Future<void>.delayed(const Duration(milliseconds: 20));
        expect(
          controller.collabSampleCasRefs['audio/rec/vox_take7.wav'],
          equals(shaHydrated),
        );

        // 3. Incoming WS `sample_cas_published` from remote peer triggers fetch + RegisterSampleCasAsset
        controller.handleIncomingCollabWsJson(<String, dynamic>{
          'type': 'sample_cas_published',
          'peer_id': 'remote_peer_99',
          'logical_path': 'audio/rec/remote_vox.wav',
          'sha256_hex': shaRemote,
        });
        await Future<void>.delayed(const Duration(milliseconds: 20));
        expect(fetchedCalls, contains(shaRemote));
        expect(
          audioProbe.registeredSamples['audio/rec/remote_vox.wav'],
          equals(wavBytes),
        );
        expect(
          controller.studioEventLog.any(
            (Map<String, dynamic> e) =>
                e['event_kind'] == 'register_sample_cas_asset' &&
                e['logical_path'] == 'audio/rec/remote_vox.wav' &&
                e['sha256_hex'] == shaRemote,
          ),
          isTrue,
        );

        // 4. Worker `collab_sample_cas_hydrated` dispatches register_sample_cas_asset
        workerTransport.emitFromWorker(<String, Object?>{
          'type': 'collab_sample_cas_hydrated',
          'logicalPath': 'audio/rec/worker_hydrated.wav',
          'sha256': shaHydrated,
          'byteLen': 48,
        });
        await Future<void>.delayed(const Duration(milliseconds: 20));
        expect(
          controller.collabSampleCasRefs['audio/rec/worker_hydrated.wav'],
          equals(shaHydrated),
        );
      },
    );
  });
}
