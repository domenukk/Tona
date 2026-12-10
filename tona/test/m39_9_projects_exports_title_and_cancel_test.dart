import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';

import 'test_font_loader.dart';

class _RecordingWebWorkerTransport implements WebWorkerTransport {
  final StreamController<Object?> _controller =
      StreamController<Object?>.broadcast();
  final List<Map<String, Object?>> sentCommands = <Map<String, Object?>>[];

  @override
  Stream<Object?> get onMessage => _controller.stream;

  @override
  void postMessage(Object message) {
    if (message is! Map<Object?, Object?>) return;
    final type = message['type']?.toString();
    if (type == 'init') {
      scheduleMicrotask(() {
        _controller.add(<String, Object?>{
          'type': 'wasm_ready',
          'projectId': message['projectId'] ?? 'default_project',
          'hasWasm': true,
          'hasEnvelopeHandler': true,
        });
      });
      return;
    }
    if (type != 'bridge_command') return;
    final reqId = message['requestId']?.toString() ?? '';
    final reqRaw = message['request'];
    final req =
        reqRaw is Map<Object?, Object?>
            ? Map<String, Object?>.from(reqRaw)
            : <String, Object?>{};
    sentCommands.add(req);
    final cmd = req['cmd']?.toString() ?? '';
    scheduleMicrotask(() {
      if (cmd == 'export_flac_audio') {
        _controller.add(<String, Object?>{
          'type': 'bridge_response',
          'requestId': reqId,
          'response': <String, Object?>{
            'status': 'flac_audio_exported',
            'flac_bytes': Uint8List.fromList(<int>[
              0x66,
              0x4C,
              0x61,
              0x43,
              0x00,
              0x00,
              0x00,
              0x22,
            ]),
            'sample_rate': req['sample_rate'] ?? 44100,
            'bit_depth': req['bit_depth'] ?? 16,
            'duration_seconds': 2.0,
          },
        });
      } else if (cmd == 'export_stems_zip') {
        _controller.add(<String, Object?>{
          'type': 'bridge_response',
          'requestId': reqId,
          'response': <String, Object?>{
            'status': 'stems_zip_exported',
            'zip_bytes': Uint8List.fromList(<int>[
              0x50,
              0x4B,
              0x03,
              0x04,
              0x14,
              0x00,
              0x00,
              0x00,
            ]),
            'entry_names': <String>['master.flac', 'lead.flac', 'kick.flac'],
            'format': req['format'] ?? 'flac',
            'duration_seconds': 2.0,
          },
        });
      } else if (cmd == 'render_offline_audio') {
        _controller.add(<String, Object?>{
          'type': 'bridge_response',
          'requestId': reqId,
          'response': <String, Object?>{
            'status': 'offline_audio_rendered',
            'wav_bytes': Uint8List.fromList(<int>[
              0x52,
              0x49,
              0x46,
              0x46,
              0x24,
              0x00,
              0x00,
              0x00,
            ]),
            'left': Float32List.fromList(<double>[0.25, -0.25, 0.5, -0.5]),
            'right': Float32List.fromList(<double>[0.25, -0.25, 0.5, -0.5]),
            'sample_rate': req['sample_rate'] ?? 48000,
            'bit_depth': req['bit_depth'] ?? 16,
            'duration_seconds': 1.0,
          },
        });
      } else {
        _controller.add(<String, Object?>{
          'type': 'bridge_response',
          'requestId': reqId,
          'response': <String, Object?>{'status': 'ok'},
        });
      }
    });
  }

  @override
  void terminate() {
    _controller.close();
  }
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  tearDown(() {
    StudioExportFileSaver.clearHistoryForTesting();
  });

  TonaStudioController createTestController({
    required Directory tempDir,
    String? initialScript,
    StudioBridgeWeb? webBridge,
  }) {
    final bridge =
        webBridge != null
            ? TonaRustBridge.open(
              storageDirPath: tempDir.path,
              explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
              serverBaseUrl: 'http://127.0.0.1:1',
            )
            : TonaRustBridge.open(storageDirPath: tempDir.path);
    return TonaStudioController(
      bridge: bridge,
      webBridge: webBridge,
      initialScript:
          initialScript ??
          'bpm: 126\nlead = PolySynth(cutoff: 2200hz)\n#main 2bars {\n  lead [C4 E4 G4 B4]\n}\n',
      initialIsPlaying: false,
    );
  }

  Directory makeTempDir(String tag) {
    final dir = Directory(
      '${Directory.systemTemp.path}/tona_m39_9_${tag}_${DateTime.now().microsecondsSinceEpoch}',
    )..createSync(recursive: true);
    addTearDown(() {
      if (dir.existsSync()) dir.deleteSync(recursive: true);
    });
    return dir;
  }

  group(
    'M39.9 Multi-Project Manager, Safe Title Double-Click, Exports & Cancel Safety',
    () {
      testWidgets(
        'top-bar project title double-click opens safe Rename dialog and NEVER overwrites user song with preset #0',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1440, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          const customUserSong =
              'bpm: 133\nacid = PolySynth(cutoff: 1850hz)\n#drop 2bars {\n  acid [F2 Ab2 C3 Eb3]\n}\n';
          final ctrl = createTestController(
            tempDir: makeTempDir('safe_title'),
            initialScript: customUserSong,
          );
          addTearDown(ctrl.dispose);
          await ctrl.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          ctrl.loadScript(customUserSong);
          expect(ctrl.presets, isNotEmpty);

          await tester.pumpWidget(
            TonaLiveStudioApp(controller: ctrl, initialShowCodeEditor: false),
          );
          await tester.pumpAndSettle();

          final titleBadge = find.byKey(
            const Key('top_bar_project_title_badge'),
          );
          expect(titleBadge, findsOneWidget);

          // Double-tap project title -> must open Rename dialog, NOT load presets.first!
          await tester.tap(titleBadge);
          await tester.pump(const Duration(milliseconds: 60));
          await tester.tap(titleBadge);
          await tester.pumpAndSettle();

          expect(
            find.byKey(const Key('rename_project_dialog')),
            findsOneWidget,
          );
          expect(ctrl.sourceCode, contains('acid = PolySynth(cutoff: 1850hz)'));
          expect(ctrl.sourceCode, contains('bpm: 133'));

          await tester.enterText(
            find.byKey(const Key('rename_project_text_field')),
            'Midnight Acid Session',
          );
          await tester.tap(find.byKey(const Key('rename_project_save_btn')));
          await tester.pumpAndSettle();

          expect(ctrl.sessionTitle, equals('Midnight Acid Session'));
          expect(ctrl.sourceCode, contains('acid = PolySynth(cutoff: 1850hz)'));
        },
      );

      testWidgets(
        'Multi-Project Manager supports New, Save As, Open/Switch, Rename, Delete, Import .tona, and relative timestamps',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1440, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          const songOne =
              'bpm: 122\npad = PolySynth(cutoff: 1400hz)\n#intro 2bars {\n  pad [A3 C4 E4]\n}\n';
          final ctrl = createTestController(
            tempDir: makeTempDir('proj_mgr'),
            initialScript: songOne,
          );
          addTearDown(ctrl.dispose);
          await ctrl.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          ctrl.loadScript(songOne);
          final originalProjectId = ctrl.activeProjectId;

          await tester.pumpWidget(
            TonaLiveStudioApp(controller: ctrl, initialShowCodeEditor: false),
          );
          await tester.pumpAndSettle();

          // Open Project Manager directly from top header
          await tester.tap(find.byKey(const Key('top_bar_projects_button')));
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('project_manager_dialog')),
            findsOneWidget,
          );

          // Relative time shown — NEVER raw ISO timestamps (`2026-` / `T00:`)
          expect(find.textContaining('Just now'), findsWidgets);
          expect(find.textContaining('T00:'), findsNothing);

          // 1. Save As duplicates active project under a new title & unique ID
          await tester.tap(
            find.byKey(const Key('project_manager_save_as_btn')),
          );
          await tester.pumpAndSettle();
          await tester.enterText(
            find.byKey(const Key('project_manager_save_as_input')),
            'Club Dub Version',
          );
          await tester.tap(
            find.byKey(const Key('project_manager_save_as_confirm_btn')),
          );
          await tester.pumpAndSettle();
          final saveAsId = ctrl.activeProjectId;
          expect(saveAsId, isNot(equals(originalProjectId)));
          expect(ctrl.sessionTitle, equals('Club Dub Version'));
          expect(ctrl.sourceCode, contains('pad = PolySynth(cutoff: 1400hz)'));

          // 2. New Song creates a truly empty song (0 instruments), clears stale track selection,
          //    and renders the empty-timeline actions immediately on the main canvas.
          await tester.tap(
            find.byKey(const Key('project_manager_new_empty_btn')),
          );
          await tester.pumpAndSettle();
          final newProjectId = ctrl.activeProjectId;
          expect(newProjectId, isNot(equals(saveAsId)));
          expect(ctrl.savedProjects.length, greaterThanOrEqualTo(3));
          expect(ctrl.lens.instruments, isEmpty);
          expect(ctrl.selectedInstrumentId, isNull);
          expect(
            find.byKey(const Key('empty_timeline_add_instrument_btn')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('empty_timeline_import_audio_btn')),
            findsOneWidget,
          );

          // Re-open Songs modal via top bar button to continue multi-song CRUD & Built-in Songs search
          await tester.tap(find.byKey(const Key('top_bar_projects_button')));
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('project_manager_dialog')),
            findsOneWidget,
          );

          // 3. Switch back to original project restores original song
          await tester.tap(
            find.byKey(Key('project_manager_open_$originalProjectId')),
          );
          await tester.pumpAndSettle();
          expect(ctrl.activeProjectId, equals(originalProjectId));
          expect(ctrl.sourceCode, contains('pad = PolySynth(cutoff: 1400hz)'));

          // 4. Rename a saved project inline
          await tester.tap(
            find.byKey(Key('project_manager_rename_btn_$saveAsId')),
          );
          await tester.pumpAndSettle();
          await tester.enterText(
            find.byKey(const Key('project_manager_rename_input')),
            'Festival Edit',
          );
          await tester.tap(
            find.byKey(const Key('project_manager_rename_confirm_btn')),
          );
          await tester.pumpAndSettle();
          expect(find.text('Festival Edit'), findsOneWidget);

          // 5. Delete a saved project with explicit confirmation
          await tester.tap(
            find.byKey(Key('project_manager_delete_btn_$newProjectId')),
          );
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('project_manager_confirm_delete_btn')),
            findsOneWidget,
          );
          await tester.tap(
            find.byKey(const Key('project_manager_confirm_delete_btn')),
          );
          await tester.pumpAndSettle();
          expect(
            ctrl.savedProjects.any((p) => p.projectId == newProjectId),
            isFalse,
          );

          // 6. Expand Import row & import .tona -> creates a new project with imported Tona source
          await tester.tap(
            find.byKey(const Key('project_manager_toggle_import')),
          );
          await tester.pumpAndSettle();
          const importedVs =
              'bpm: 140\nlead = PolySynth(cutoff: 3100hz)\n#rave 2bars {\n  lead [D4 F4 A4 C5]\n}\n';
          StudioExportFileSaver.filePickerOverrideForTesting =
              (_) async => PickedStudioFile(
                name: 'warehouse_rave.tona',
                bytes: Uint8List.fromList(utf8.encode(importedVs)),
              );
          await tester.tap(
            find.byKey(const Key('project_manager_import_vs_btn')),
          );
          await tester.pumpAndSettle();
          expect(ctrl.sessionTitle, equals('warehouse rave'));
          expect(ctrl.sourceCode, contains('bpm: 140'));
          expect(ctrl.sourceCode, contains('cutoff: 3100hz'));

          // 7. Built-in Songs tab shows unified presets list with search & 1-tap open
          await tester.tap(find.byKey(const Key('songs_tab_library_songs')));
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('songs_library_search_input')),
            findsOneWidget,
          );
          final firstPreset = ctrl.allSongsAndPresets.first;
          await tester.enterText(
            find.byKey(const Key('songs_library_search_input')),
            firstPreset.name,
          );
          await tester.pumpAndSettle();
          await tester.tap(
            find.byKey(Key('songs_library_row_${firstPreset.id}')),
          );
          await tester.pumpAndSettle();
          expect(find.byKey(const Key('project_manager_dialog')), findsNothing);
          expect(ctrl.activePresetName, equals(firstPreset.name));
          expect(ctrl.sourceCode, equals(firstPreset.code));
        },
      );

      testWidgets(
        'Preferences Export UI exposes FLAC, single-download Stems ZIP, SR/dither/normalize, honest muxed Web video, confidentiality scrub, and cancel-safe file picker',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1440, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          final transport = _RecordingWebWorkerTransport();
          final webBridge = StudioBridgeWeb(
            transport: transport,
            projectId: 'm39_9_exports',
          );
          final ctrl = createTestController(
            tempDir: makeTempDir('exports_ui'),
            webBridge: webBridge,
          );
          addTearDown(ctrl.dispose);

          final savedFiles = <String, ({List<int> bytes, String mimeType})>{};
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: PreferencesModal(
                  initialPreferences: ctrl.preferences,
                  onSavePreferences: (_) {},
                  controller: ctrl,
                  initialTabName: 'video_export',
                  isWebOverride: true,
                  fileSaverOverride: (
                    String name,
                    List<int> bytes,
                    String mime,
                  ) {
                    savedFiles[name] = (bytes: bytes, mimeType: mime);
                  },
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // Select FLAC + 96 kHz + -14 LUFS Streaming + TPDF Dither
          await tester.tap(find.byKey(const Key('pref_export_format_flac')));
          await tester.tap(find.byKey(const Key('pref_export_sr_96000')));
          await tester.tap(
            find.byKey(const Key('pref_export_norm_lufs_minus_14')),
          );
          await tester.tap(find.byKey(const Key('pref_export_dither_tpdf')));
          await tester.pumpAndSettle();

          // 1. Export FLAC (Lossless) -> real fLaC header + mastering options transmitted
          await tester.tap(find.byKey(const Key('pref_export_flac_btn')));
          await tester.pumpAndSettle();
          final flacCmd = transport.sentCommands.lastWhere(
            (c) => c['cmd'] == 'export_flac_audio',
          );
          expect(flacCmd['sample_rate'], equals(96000));
          expect(flacCmd['mode'], equals('lufs_minus_14'));
          final flacEvent = flacCmd['event'] as Map<Object?, Object?>;
          expect(flacEvent['dither'], equals('tpdf'));
          expect(flacEvent['normalize'], equals('lufs_minus_14'));

          final flacEntry = savedFiles.entries.firstWhere(
            (e) => e.key.endsWith('.flac'),
          );
          expect(flacEntry.value.mimeType, equals('audio/flac'));
          expect(
            flacEntry.value.bytes.sublist(0, 4),
            equals(<int>[0x66, 0x4C, 0x61, 0x43]),
          );

          // 2. Export Stems (.zip) -> SINGLE download with PK\x03\x04 ZIP header
          savedFiles.clear();
          await tester.tap(find.byKey(const Key('pref_export_stems_zip_btn')));
          await tester.pumpAndSettle();
          expect(savedFiles.length, equals(1));
          final zipEntry = savedFiles.entries.single;
          expect(zipEntry.key, endsWith('_stems.zip'));
          expect(zipEntry.value.mimeType, equals('application/zip'));
          expect(
            zipEntry.value.bytes.sublist(0, 4),
            equals(<int>[0x50, 0x4B, 0x03, 0x04]),
          );

          // 3. Real Muxed Web Audio+Video Export saves with honest negotiated .webm container
          savedFiles.clear();
          StudioExportFileSaver.muxedVideoOverrideForTesting = ({
            required int width,
            required int height,
            required double fps,
            required double durationSeconds,
            required Float32List audioLeft,
            required Float32List audioRight,
            required int sampleRate,
            required String preset,
            required String preferredFormat,
          }) async {
            expect(audioLeft.length, greaterThan(0));
            expect(audioRight.length, greaterThan(0));
            return MuxedWebVideoArtifact(
              bytes: Uint8List.fromList(<int>[0x1A, 0x45, 0xDF, 0xA3]),
              extension: 'webm',
              mimeType: 'video/webm;codecs=vp9,opus',
            );
          };
          await tester.tap(find.byKey(const Key('pref_export_video_mp4_btn')));
          await tester.pumpAndSettle();
          final muxedEntry = savedFiles.entries.single;
          expect(muxedEntry.key, endsWith('.webm'));
          expect(
            muxedEntry.value.mimeType,
            equals('video/webm;codecs=vp9,opus'),
          );

          // 4. Cancelled file picker ALWAYS resets isExporting to false (never stuck!)
          StudioExportFileSaver.filePickerOverrideForTesting =
              (_) async => null;
          await tester.tap(find.byKey(const Key('pref_import_vs_btn')));
          await tester.pumpAndSettle();
          expect(ctrl.isExporting, isFalse);
          expect(find.byType(LinearProgressIndicator), findsNothing);
          final flacBtn = tester.widget<ElevatedButton>(
            find.byKey(const Key('pref_export_flac_btn')),
          );
          expect(flacBtn.onPressed, isNotNull);

          // 5. Confidentiality hygiene scrub on AI Co-Producer tab
          await tester.tap(find.byKey(const Key('pref_tab_agent')));
          await tester.pumpAndSettle();
          expect(
            find.text('Custom API / Agent Proxy Endpoint'),
            findsOneWidget,
          );
          expect(find.textContaining('corp.'), findsNothing);
        },
      );

      test(
        'Native FFI persists Multi-Project CRUD durably to disk across restart and exports real FLAC & Stems ZIP',
        () async {
          final dir = makeTempDir('native_ffi_durability');
          const songA =
              'bpm: 124\nlead = PolySynth(cutoff: 1800hz)\n#main 2bars {\n  lead [C4 E4 G4 B4]\n}\n';
          const songB =
              'bpm: 136\nbass = Saw(cutoff: 450hz)\n#drop 2bars {\n  bass [F1 ~ C2 ~]\n}\n';

          final ctrl1 = createTestController(
            tempDir: dir,
            initialScript: songA,
          );
          expect(ctrl1.bridge.isNativeFfiBound, isTrue);
          await ctrl1.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          ctrl1.loadScript(songA);

          await ctrl1.refreshSavedProjects();
          final createdB = await ctrl1.createNewProject(
            title: 'Native Warehouse',
            initialScript: songB,
          );
          final savedAs = await ctrl1.saveProjectAs('Native Warehouse VIP');
          await ctrl1.renameProject(
            'Native Dub Master',
            projectId: savedAs.projectId,
          );

          expect(
            File('${dir.path}/projects_catalog.json').existsSync(),
            isTrue,
          );
          expect(
            File('${dir.path}/${createdB.projectId}.tona').existsSync(),
            isTrue,
          );
          expect(
            File('${dir.path}/${savedAs.projectId}.tona').existsSync(),
            isTrue,
          );

          // Native FFI lossless FLAC (`fLaC`) and Stems ZIP (`PK\x03\x04`) exports
          final flacBytes = await ctrl1.exportFlacMaster(
            sampleRate: 48000,
            bitDepth: 16,
            durationSeconds: 0.2,
            dither: StudioAudioDitherMode.tpdf16Bit,
            normalize: StudioAudioNormalizationMode.peakMinus1Dbtp,
          );
          expect(flacBytes.length, greaterThan(44));
          expect(
            flacBytes.sublist(0, 4),
            equals(<int>[0x66, 0x4C, 0x61, 0x43]),
          );

          final zipResult = await ctrl1.exportStemsZipArchive(
            format: StudioAudioExportFormat.flac,
            sampleRate: 44100,
            bitDepth: 16,
            durationSeconds: 0.2,
          );
          expect(
            zipResult.zipBytes.sublist(0, 4),
            equals(<int>[0x50, 0x4B, 0x03, 0x04]),
          );
          expect(zipResult.entryNames, contains('master.flac'));
          expect(zipResult.entryNames, contains('bass.flac'));

          ctrl1.dispose();

          // Brand-new controller & FFI studio handle pointing at the same storage dir restores all projects!
          final ctrl2 = createTestController(tempDir: dir);
          addTearDown(ctrl2.dispose);
          final restored = await ctrl2.refreshSavedProjects();
          expect(
            restored.any(
              (SavedProjectRecord p) => p.projectId == createdB.projectId,
            ),
            isTrue,
          );
          expect(
            restored.any(
              (SavedProjectRecord p) => p.title == 'Native Dub Master',
            ),
            isTrue,
          );
          final switched = await ctrl2.switchToProject('default_project');
          expect(switched, isNotNull);
          expect(ctrl2.sourceCode, contains('bpm: 124'));
          expect(ctrl2.sourceCode, contains('cutoff: 1800hz'));
        },
      );

      testWidgets(
        'Multi-section ExportStudioModal collapses >3 sections into dropdown & renders zero overflow across 1440x900, 1024x768, and 390x844',
        (WidgetTester tester) async {
          const sixSectionSong = '''
bpm: 128
kick = Drum(#kick, gain: 0.8)
#s1 2bars { kick [X _ _ _] }
#s2 2bars { kick [X _ _ _] }
#s3 2bars { kick [X _ _ _] }
#s4 2bars { kick [X _ _ _] }
#s5 2bars { kick [X _ _ _] }
#s6 2bars { kick [X _ _ _] }
song { #s1 #s2 #s3 #s4 #s5 #s6 }
''';
          final ctrl = createTestController(
            tempDir: makeTempDir('export_multi_sec'),
            initialScript: sixSectionSong,
          );
          addTearDown(ctrl.dispose);
          await ctrl.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          ctrl.loadScript(sixSectionSong, quantized: false);

          for (final vp in const <Size>[
            Size(1440, 900),
            Size(1024, 768),
            Size(390, 844),
          ]) {
            tester.view.physicalSize = vp;
            tester.view.devicePixelRatio = 1.0;
            addTearDown(() {
              tester.view.resetPhysicalSize();
              tester.view.resetDevicePixelRatio();
            });
            await tester.pumpWidget(
              MaterialApp(
                home: Scaffold(
                  body: StudioThemeScope(
                    theme: ctrl.themeManager.theme,
                    themeManager: ctrl.themeManager,
                    child: ExportStudioModal(
                      key: ValueKey<Size>(vp),
                      controller: ctrl,
                      isWebOverride: true,
                    ),
                  ),
                ),
              ),
            );
            await tester.pumpAndSettle();
            expect(tester.takeException(), isNull);
            expect(
              find.byKey(const Key('export_studio_scope_section_dropdown')),
              findsOneWidget,
            );
            expect(
              find.byKey(const Key('export_studio_scope_section_s1')),
              findsNothing,
            );

            // Switch to Import & Files tab and verify zero overflow at this viewport
            await tester.tap(find.byKey(const Key('export_studio_tab_import')));
            await tester.pumpAndSettle();
            expect(tester.takeException(), isNull);
            expect(
              find.byKey(const Key('export_studio_import_midi_btn')),
              findsOneWidget,
            );

            // Return to Export tab and expand Video & Visuals
            await tester.tap(find.byKey(const Key('export_studio_tab_export')));
            await tester.pumpAndSettle();
            await tester.tap(
              find.byKey(const Key('export_studio_toggle_video_options')),
            );
            await tester.pumpAndSettle();
            expect(tester.takeException(), isNull);
            expect(
              find.byKey(const Key('export_studio_scene_dropdown')),
              findsOneWidget,
            );
          }
        },
      );
    },
  );
}
