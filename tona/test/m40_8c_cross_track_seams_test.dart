import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/features/arranger/sample_timeline_painters.dart'
    show ActiveCompSegment, CompTakeLane;
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/center_arrangement_timeline.dart';
import 'package:tona/src/features/studio/timeline_comp_and_warp_extension.dart';

import 'test_font_loader.dart';
import 'm40_8c_cross_track_seams_test_harness.dart';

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
        final controller = makeNativeController(
          storageDir: tempDir,
          script: initialScript,
        );
        addTearDown(controller.dispose);
        controller.collab.setSessionTitle('Keep My Groove');
        final smfBytes = buildMinimalSmfBytes();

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
        final transport = InMemoryWorkerTransport(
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
        final webCtrl = makeWebWorkerController(webBridge: wb);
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
        setViewport(tester, const Size(1280, 720));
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
        final transport = InMemoryWorkerTransport(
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
        final audioDriver = ProbeWebAudioDriver();
        final controller = makeWebWorkerController(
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
          buildPcm16MonoWav(frames: 4410, amplitude: 22000),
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
          tester.view.physicalSize = const Size(1280, 720);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });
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
            find.byKey(const Key('timeline_tools_overflow_menu')),
          );
          await tester.pumpAndSettle();
          await tester.tap(
            find.byKey(const Key('timeline_take_lanes_overflow_item')),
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
          buildPcm16MonoWav(frames: 4410),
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
  });
}
