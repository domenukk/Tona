import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';

import 'test_font_loader.dart';

const List<String> _kBannedUiTrademarks = <String>[
  'ableton',
  'op-1',
  'op-xy',
  'ko-ii',
  'skynet',
  'bitwig',
  'logic pro',
  'fl studio',
  'pro tools',
];

const String _kStarterSong = '''
bpm: 124
root: C3
scale: #minor

kick = Drum(#kick, gain: 0.7)
lead = PolySynth(waveform: #saw, cutoff: 1.6khz, gain: 0.5).delay(mix: 0.25)

mix {
    kick 0db
    lead -2db pan: -0.15
}

#intro 1bar {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    lead [C4:4 Eb4:4 G4:4 Bb4:4]
}

song {
    #intro
}
''';

const String _kLongShaderSong = '''
bpm: 120
root: D3
scale: #major

lead = PolySynth(waveform: #saw, cutoff: 2khz, gain: 0.45)
viz = VideoOut(scene: #neon_tunnel, bloom: 1.2, shader: "vec3(abs(uv.x) * bass, abs(uv.y) * mid, 0.5 + 0.5 * sin(beat))")

#part_a 40bars {
    lead [D4:4 F#4:4 A4:4 D5:4]
}
#part_b 40bars {
    lead [G4:4 B4:4 D5:4 F#5:4]
}

song {
    #part_a
    #part_b
}
''';

Uint8List _buildSmfBytes({
  required double bpm,
  required String melodicName,
  required List<int> melodicPitches,
  required String drumName,
  required List<int> gmDrumNotes,
}) {
  void pushVlq(List<int> out, int value) {
    final tmp = <int>[value & 0x7F];
    var v = value >> 7;
    while (v > 0) {
      tmp.add((v & 0x7F) | 0x80);
      v >>= 7;
    }
    for (var i = tmp.length - 1; i >= 0; i--) {
      out.add(tmp[i]);
    }
  }

  List<int> u32Be(int v) => <int>[
    (v >> 24) & 0xFF,
    (v >> 16) & 0xFF,
    (v >> 8) & 0xFF,
    v & 0xFF,
  ];

  final usPerQn = (60000000.0 / bpm).round().clamp(1, 0xFFFFFF);
  final trk0 = <int>[
    0x00, 0xFF, 0x58, 0x04, 0x04, 0x02, 0x18, 0x08, // 4/4
    0x00, 0xFF, 0x59, 0x02, 0x02, 0x00, // D major
    0x00,
    0xFF,
    0x51,
    0x03,
    (usPerQn >> 16) & 0xFF,
    (usPerQn >> 8) & 0xFF,
    usPerQn & 0xFF,
    0x00, 0xFF, 0x2F, 0x00,
  ];

  final melNameBytes = utf8.encode(melodicName);
  final trk1 = <int>[0x00, 0xFF, 0x03];
  pushVlq(trk1, melNameBytes.length);
  trk1.addAll(melNameBytes);
  for (final pitch in melodicPitches) {
    pushVlq(trk1, 0);
    trk1.addAll(<int>[0x90, pitch & 0x7F, 104]);
    pushVlq(trk1, 480);
    trk1.addAll(<int>[0x80, pitch & 0x7F, 64]);
  }
  trk1.addAll(const <int>[0x00, 0xFF, 0x2F, 0x00]);

  final drmNameBytes = utf8.encode(drumName);
  final trk2 = <int>[0x00, 0xFF, 0x03];
  pushVlq(trk2, drmNameBytes.length);
  trk2.addAll(drmNameBytes);
  for (final drum in gmDrumNotes) {
    pushVlq(trk2, 0);
    trk2.addAll(<int>[0x99, drum & 0x7F, 112]);
    pushVlq(trk2, 240);
    trk2.addAll(<int>[0x89, drum & 0x7F, 64]);
  }
  trk2.addAll(const <int>[0x00, 0xFF, 0x2F, 0x00]);

  final tracks = <List<int>>[trk0, trk1, trk2];
  final smf = <int>[
    ...utf8.encode('MThd'),
    ...u32Be(6),
    0x00, 0x01,
    0x00, tracks.length,
    0x01, 0xE0, // 480 PPQN
  ];
  for (final t in tracks) {
    smf.addAll(utf8.encode('MTrk'));
    smf.addAll(u32Be(t.length));
    smf.addAll(t);
  }
  return Uint8List.fromList(smf);
}

Future<void> _settle(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 300));
  await tester.pump(const Duration(milliseconds: 60));
}

Future<void> _configureViewport(WidgetTester tester, Size size) async {
  await tester.binding.setSurfaceSize(size);
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<TonaStudioController> _createFfiController(
  String tag, {
  String script = _kStarterSong,
}) async {
  final dir = Directory.systemTemp.createTempSync('tona_m40_4_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  final ctrl = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialScript: script,
    initialIsPlaying: false,
  );
  addTearDown(ctrl.dispose);
  expect(ctrl.bridge.isNativeFfiBound, isTrue);
  await ctrl.initialize(startTelemetryLoop: false, restoreFromDisk: false);
  ctrl.loadScript(script, quantized: false);
  return ctrl;
}

bool _isBorderless(BoxDecoration? deco) {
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

void _assertBrandFreeTexts(WidgetTester tester, String contextLabel) {
  for (final el in find.byType(Text).evaluate()) {
    final w = el.widget as Text;
    final txt = (w.data ?? w.textSpan?.toPlainText() ?? '').toLowerCase();
    for (final brand in _kBannedUiTrademarks) {
      expect(
        txt.contains(brand),
        isFalse,
        reason: '$contextLabel rendered trademark "$brand" in "$txt"',
      );
    }
  }
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  tearDown(StudioExportFileSaver.clearHistoryForTesting);

  group('M40.4 — First-Class Borderless Export Studio, Shader Video & MIDI Append', () {
    testWidgets(
      '1. ExportStudioModal opens in 1 click from Desktop Top Bar (1440x900 & 1280x720 unclipped), More menu, Projects dialog, and Cmd+K Command Palette',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final ctrl = await _createFfiController('entry_points');

        await tester.pumpWidget(
          TonaLiveStudioApp(controller: ctrl, initialShowCodeEditor: false),
        );
        await _settle(tester);
        expect(tester.takeException(), isNull);

        // A. Desktop 1440x900 Top Bar 1-click Export button (borderless, >=24px, monochrome, brand-free)
        final exportBtn = find.byKey(const Key('top_bar_export_button'));
        expect(exportBtn, findsOneWidget);
        final rect1440 = tester.getRect(exportBtn);
        expect(rect1440.width, greaterThanOrEqualTo(24.0));
        expect(rect1440.height, greaterThanOrEqualTo(24.0));
        expect(rect1440.right, lessThanOrEqualTo(1440.0));
        expect(
          tester.getRect(find.byKey(const Key('top_bar_more_menu'))).right,
          lessThanOrEqualTo(1440.0),
        );

        await tester.tap(exportBtn);
        await _settle(tester);
        expect(find.byKey(const Key('export_studio_modal')), findsOneWidget);
        _assertBrandFreeTexts(tester, 'ExportStudioModal@1440');

        // Verify borderless format cards & unselected monochrome pills.
        for (final key in const <Key>[
          Key('export_studio_wav_btn'),
          Key('export_studio_flac_btn'),
          Key('export_studio_stems_zip_btn'),
          Key('export_studio_midi_btn'),
          Key('export_studio_als_btn'),
          Key('export_studio_video_btn'),
          Key('export_studio_gif_btn'),
          Key('export_studio_tona_btn'),
        ]) {
          final tile = find.byKey(key);
          expect(tile, findsOneWidget);
          final size = tester.getSize(tile);
          expect(size.width, greaterThanOrEqualTo(28.0));
          expect(size.height, greaterThanOrEqualTo(28.0));
          final container = tester.widget<Container>(
            find.descendant(of: tile, matching: find.byType(Container)).first,
          );
          expect(_isBorderless(container.decoration as BoxDecoration?), isTrue);
        }

        await tester.tap(find.byKey(const Key('export_studio_close_btn')));
        await _settle(tester);
        expect(find.byKey(const Key('export_studio_modal')), findsNothing);

        // B. More menu -> Export Studio...
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await _settle(tester);
        await tester.tap(find.byKey(const Key('top_bar_more_export')));
        await _settle(tester);
        expect(find.byKey(const Key('export_studio_modal')), findsOneWidget);
        await tester.tap(find.byKey(const Key('export_studio_close_btn')));
        await _settle(tester);

        // C. Songs dialog -> Import toggle reveals MIDI import, Export button opens Export Studio
        await tester.tap(find.byKey(const Key('top_bar_projects_button')));
        await _settle(tester);
        expect(find.byKey(const Key('project_manager_dialog')), findsOneWidget);
        await tester.tap(
          find.byKey(const Key('project_manager_toggle_import')),
        );
        await _settle(tester);
        expect(
          find.byKey(const Key('project_manager_import_midi_btn')),
          findsOneWidget,
        );
        await tester.tap(find.byKey(const Key('project_manager_export_btn')));
        await _settle(tester);
        expect(find.byKey(const Key('export_studio_modal')), findsOneWidget);
        await tester.tap(find.byKey(const Key('export_studio_close_btn')));
        await _settle(tester);

        // D. Cmd+K Command Palette -> Open Export Studio
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await _settle(tester);
        final cmdPaletteItem = find.byKey(
          const Key('top_bar_command_palette_button'),
        );
        await tester.ensureVisible(cmdPaletteItem);
        await _settle(tester);
        await tester.tap(cmdPaletteItem);
        await _settle(tester);
        await tester.enterText(find.byType(TextField).first, 'Export Video');
        await _settle(tester);
        expect(
          find.text(kIsWeb ? 'Export Video (WebM)' : 'Export Video (MP4)'),
          findsOneWidget,
        );
        await tester.enterText(
          find.byType(TextField).first,
          'Export Project Bundle',
        );
        await _settle(tester);
        expect(find.text('Export Project Bundle (.tona)'), findsOneWidget);
        await tester.enterText(find.byType(TextField).first, 'Export Studio');
        await _settle(tester);
        _assertBrandFreeTexts(tester, 'CommandPalette[Export]');
        expect(find.text('Open Export Studio'), findsOneWidget);
        await tester.tap(find.text('Open Export Studio'));
        await _settle(tester);
        expect(find.byKey(const Key('export_studio_modal')), findsOneWidget);
        await tester.tap(find.byKey(const Key('export_studio_close_btn')));
        await _settle(tester);

        // E. 1280x720 compact desktop: Top Bar Export & More Menu stay 100% unclipped!
        await tester.binding.setSurfaceSize(const Size(1280, 720));
        tester.view.physicalSize = const Size(1280, 720);
        await _settle(tester);
        expect(tester.takeException(), isNull);
        final rect1280 = tester.getRect(
          find.byKey(const Key('top_bar_export_button')),
        );
        final more1280 = tester.getRect(
          find.byKey(const Key('top_bar_more_menu')),
        );
        expect(rect1280.width, greaterThanOrEqualTo(24.0));
        expect(rect1280.right, lessThanOrEqualTo(1280.0));
        expect(more1280.right, lessThanOrEqualTo(1280.0));

        // F. 390x844 mobile: ExportStudioModal meets >= 40px touch floor without overflow!
        await tester.binding.setSurfaceSize(const Size(390, 844));
        tester.view.physicalSize = const Size(390, 844);
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: StudioThemeScope(
                theme: ctrl.themeManager.theme,
                themeManager: ctrl.themeManager,
                child: ExportStudioModal(controller: ctrl),
              ),
            ),
          ),
        );
        await _settle(tester);
        expect(tester.takeException(), isNull);
        expect(
          tester
              .getSize(find.byKey(const Key('export_studio_close_btn')))
              .height,
          greaterThanOrEqualTo(40.0),
        );
        expect(
          tester
              .getSize(find.byKey(const Key('export_studio_scope_full')))
              .height,
          greaterThanOrEqualTo(40.0),
        );
      },
    );

    testWidgets(
      '2. ExportStudioModal downloads valid WAV, FLAC, Stems ZIP, MIDI, Live Set (.als), GIF, .tona, and unclipped >120s real-shader Web Video',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final ctrl = await _createFfiController('all_formats');
        final saved = <String, ({Uint8List bytes, String mime})>{};

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: StudioThemeScope(
                theme: ctrl.themeManager.theme,
                themeManager: ctrl.themeManager,
                child: ExportStudioModal(
                  controller: ctrl,
                  fileSaverOverride: (
                    String name,
                    List<int> bytes,
                    String mime,
                  ) {
                    saved[name] = (
                      bytes: Uint8List.fromList(bytes),
                      mime: mime,
                    );
                  },
                ),
              ),
            ),
          ),
        );
        await _settle(tester);

        // Configure mastering options: 48 kHz, 16-bit, TPDF dither, -1.0 dBTP normalize
        await tester.tap(find.byKey(const Key('export_studio_bits_16')));
        await tester.tap(find.byKey(const Key('export_studio_dither_toggle')));
        await tester.tap(
          find.byKey(const Key('export_studio_norm_peak_minus_1')),
        );
        await _settle(tester);

        for (final key in const <Key>[
          Key('export_studio_wav_btn'),
          Key('export_studio_flac_btn'),
          Key('export_studio_stems_zip_btn'),
          Key('export_studio_midi_btn'),
          Key('export_studio_als_btn'),
          Key('export_studio_gif_btn'),
          Key('export_studio_tona_btn'),
        ]) {
          await tester.ensureVisible(find.byKey(key));
          await tester.tap(find.byKey(key));
          await tester.pumpAndSettle();
        }

        // Verify exact binary signatures across all 7 native-rendered downloads.
        final wav =
            saved.entries.firstWhere((e) => e.key.endsWith('.wav')).value.bytes;
        expect(String.fromCharCodes(wav.sublist(0, 4)), equals('RIFF'));
        final flac =
            saved.entries
                .firstWhere((e) => e.key.endsWith('.flac'))
                .value
                .bytes;
        expect(flac.sublist(0, 4), equals(<int>[0x66, 0x4C, 0x61, 0x43]));
        final zip =
            saved.entries
                .firstWhere((e) => e.key.endsWith('_stems.zip'))
                .value
                .bytes;
        expect(zip.sublist(0, 4), equals(<int>[0x50, 0x4B, 0x03, 0x04]));
        final mid =
            saved.entries.firstWhere((e) => e.key.endsWith('.mid')).value.bytes;
        expect(String.fromCharCodes(mid.sublist(0, 4)), equals('MThd'));
        final als =
            saved.entries.firstWhere((e) => e.key.endsWith('.als')).value.bytes;
        expect(als.sublist(0, 2), equals(<int>[0x1F, 0x8B]));
        expect(
          ctrl.lastStatusBanner?.toLowerCase().contains('ableton'),
          isFalse,
        );
        final gif =
            saved.entries.firstWhere((e) => e.key.endsWith('.gif')).value.bytes;
        expect(String.fromCharCodes(gif.sublist(0, 6)), equals('GIF89a'));
        expect(gif.last, equals(0x3B));
        final tonaBundle =
            saved.entries
                .firstWhere((e) => e.key.endsWith('.tona'))
                .value
                .bytes;
        expect(String.fromCharCodes(tonaBundle.sublist(0, 4)), equals('TONA'));

        // Verify unclipped > 120s song duration (80 bars @ 120 BPM = 160.0s = 2:40.0) and
        // compiled GLSL ES 3.00 .tona custom shader forwarded into Web video muxer!
        ctrl.loadScript(_kLongShaderSong, quantized: false);
        await _settle(tester);
        expect(ctrl.computeFullSongDurationSeconds(), closeTo(160.0, 0.5));
        expect(find.text('2:40.0'), findsOneWidget);

        saved.clear();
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
          expect(durationSeconds, closeTo(160.0, 1.0));
          expect(audioLeft.length, greaterThan(sampleRate * 120));
          return MuxedWebVideoArtifact(
            bytes: Uint8List.fromList(const <int>[0x1A, 0x45, 0xDF, 0xA3]),
            extension: 'webm',
            mimeType: 'video/webm;codecs=vp9,opus',
          );
        };
        await tester.ensureVisible(
          find.byKey(const Key('export_studio_video_btn')),
        );
        await tester.tap(find.byKey(const Key('export_studio_video_btn')));
        await tester.pumpAndSettle();

        final errFinder = find.byKey(const Key('export_studio_error_text'));
        final errText =
            errFinder.evaluate().isNotEmpty
                ? tester.widget<Text>(errFinder).data
                : null;
        expect(
          saved.keys,
          hasLength(1),
          reason:
              'Expected 1 saved video artifact; errText=$errText, diags=${ctrl.lens.diagnostics.map((d) => '${d.severity}:${d.message}').toList()}',
        );
        expect(saved.keys.single, endsWith('.webm'));
        final forwarded =
            StudioExportFileSaver.lastMuxedVideoOptionsForTesting!;
        expect((forwarded['durationSeconds'] as double), closeTo(160.0, 1.0));
        expect(forwarded['preset'], isNull); // Defaults to "From Script"!
        await tester.tap(
          find.byKey(const Key('export_studio_toggle_video_options')),
        );
        await _settle(tester);
        expect(
          find.byKey(const Key('export_studio_scene_dropdown')),
          findsOneWidget,
        );
        expect(forwarded['shaderSource'] as String, contains('bass'));
        expect(
          forwarded['compiledGlslEs300'] as String,
          contains('#version 300 es'),
        );

        // Verify Scope: Section (#part_b, starting at bar 41 = beat 160.0, 40 bars = 80.0s)
        // AND explicit scene selector override forward exact startBeat, duration, and scene!
        saved.clear();
        await tester.ensureVisible(
          find.byKey(const Key('export_studio_scope_section_part_b')),
        );
        await tester.tap(
          find.byKey(const Key('export_studio_scope_section_part_b')),
        );
        await tester.tap(find.byKey(const Key('export_studio_scene_dropdown')));
        await tester.pumpAndSettle();
        await tester.ensureVisible(
          find.byKey(const Key('export_studio_scene_neon_tunnel')),
        );
        await tester.tap(
          find.byKey(const Key('export_studio_scene_neon_tunnel')),
        );
        await _settle(tester);
        expect(find.text('1:20.0'), findsOneWidget);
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
          expect(durationSeconds, closeTo(80.0, 1.0));
          expect(preset, equals('neon_tunnel'));
          return MuxedWebVideoArtifact(
            bytes: Uint8List.fromList(const <int>[0x1A, 0x45, 0xDF, 0xA3]),
            extension: 'webm',
            mimeType: 'video/webm;codecs=vp9,opus',
          );
        };
        await tester.ensureVisible(
          find.byKey(const Key('export_studio_video_btn')),
        );
        await tester.tap(find.byKey(const Key('export_studio_video_btn')));
        await tester.pumpAndSettle();
        final scopedOpts =
            StudioExportFileSaver.lastMuxedVideoOptionsForTesting!;
        expect((scopedOpts['startBeat'] as double), closeTo(160.0, 0.01));
        expect((scopedOpts['durationSeconds'] as double), closeTo(80.0, 1.0));
        expect(scopedOpts['preset'], equals('neon_tunnel'));
      },
    );

    testWidgets(
      '3. MIDI (.mid) import supports both non-destructive Append Tracks and New Project cleanly',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final ctrl = await _createFfiController('midi_append');

        final smf = _buildSmfBytes(
          bpm: 132.0,
          melodicName:
              'lead', // Collides with existing `lead` -> must uniquify to `lead_2`!
          melodicPitches: const <int>[62, 66, 69, 74],
          drumName: 'drums',
          gmDrumNotes: const <int>[36, 38, 42, 46, 39],
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: StudioThemeScope(
                theme: ctrl.themeManager.theme,
                themeManager: ctrl.themeManager,
                child: ExportStudioModal(controller: ctrl),
              ),
            ),
          ),
        );
        await _settle(tester);

        // Switch to the progressive-disclosure Import & Files tab.
        await tester.tap(find.byKey(const Key('export_studio_tab_import')));
        await _settle(tester);

        // 1. Default Append Tracks mode preserves existing `kick` + `lead.delay` AND appends uniquified MIDI + GM drum tracks!
        StudioExportFileSaver.filePickerOverrideForTesting =
            (_) async => PickedStudioFile(name: 'hook_riff.mid', bytes: smf);
        await tester.ensureVisible(
          find.byKey(const Key('export_studio_import_midi_btn')),
        );
        await tester.tap(
          find.byKey(const Key('export_studio_import_midi_btn')),
        );
        await tester.pumpAndSettle();

        expect(ctrl.sourceCode, contains('cutoff: 1.6khz'));
        expect(ctrl.sourceCode, contains('.delay(mix: 0.25)'));
        expect(ctrl.sourceCode, contains('lead_2'));
        expect(ctrl.sourceCode, contains('PolySynth(waveform: #saw)'));
        expect(ctrl.sourceCode, contains('#midi_import'));
        expect(ctrl.sourceCode, contains('Drum(#snare)'));
        expect(ctrl.sourceCode, contains('Drum(#hat_closed)'));
        expect(ctrl.sourceCode, contains('Drum(#hat_open)'));
        expect(ctrl.sourceCode, contains('Drum(#clap)'));
        expect(ctrl.isExporting, isFalse);

        // 2. Switch to New Project mode -> creates EXACTLY ONE distinct new project (zero orphan
        //    empty starter duplicate!) preserving FF 59 D major & 132 BPM with synced activeProjectId!
        final prevProjectId = ctrl.activeProjectId;
        final prevProjectCount = ctrl.savedProjects.length;
        await tester.ensureVisible(
          find.byKey(const Key('export_studio_midi_mode_new')),
        );
        await tester.tap(find.byKey(const Key('export_studio_midi_mode_new')));
        await _settle(tester);
        StudioExportFileSaver.filePickerOverrideForTesting =
            (_) async =>
                PickedStudioFile(name: 'festival_anthem.mid', bytes: smf);
        await tester.ensureVisible(
          find.byKey(const Key('export_studio_import_midi_btn')),
        );
        await tester.tap(
          find.byKey(const Key('export_studio_import_midi_btn')),
        );
        await tester.pumpAndSettle();

        expect(ctrl.activeProjectId, isNot(equals(prevProjectId)));
        expect(ctrl.savedProjects.length, equals(prevProjectCount + 1));
        expect(
          ctrl.savedProjects
              .singleWhere((p) => p.projectId == ctrl.activeProjectId)
              .title,
          equals('festival anthem'),
        );
        expect(ctrl.sessionTitle, equals('festival anthem'));
        expect(ctrl.sourceCode, contains('bpm: 132'));
        expect(ctrl.sourceCode, contains('root: D3'));
        expect(ctrl.sourceCode, contains('scale: #major'));
        expect(ctrl.isExporting, isFalse);
      },
    );
  });
}
