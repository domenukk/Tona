import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart'
    show resolveStudioBridgeCommandTimeout;
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/studio/device_modulator_slot_bar.dart';

import 'test_font_loader.dart';

const String _kEightSecondSong = '''
bpm: 120
root: C3
scale: #minor

kick = Drum(#kick, gain: 0.72)
lead = PolySynth(waveform: #saw, cutoff: 1200hz, res: 0.35, gain: 0.5)
  .chorus(rate: 0.85hz, depth: 0.58, mix: 0.45)

macro energy = 0.62 {
    lead.cutoff: 400hz..5khz
}

#intro 2bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    lead [C4:4 Eb4:4 G4:4 Bb4:4]
}

#drop 2bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    lead [F4:4 Ab4:4 C5:4 Eb5:4]
}

song {
    #intro
    #drop
}
''';

const String _kCombinedMacroAndRealModsSong = '''
bpm: 124
root: D3
scale: #minor

kick = Drum(#kick, gain: 0.7)
lead = PolySynth(waveform: #saw, cutoff: 1400hz, res: 0.40, gain: 0.5)
  .phaser(rate: 0.5hz, depth: 0.65)

macro energy = 0.62 {
    lead.cutoff: 400hz..5khz
}

wobble = Lfo(rate: 2hz, shape: #sine)
wobble * 1.2khz -> lead.cutoff

pump = EnvFollow(attack: 10ms, release: 100ms)
pump * 0.55 -> lead.res

#main 2bars {
    kick [X _ _ _  X _ _ _]
    lead [D4:4 F4:4 A4:4 C5:4]
}

song {
    #main
}
''';

({int width, int height, int frameCount, int totalDelayCs}) _inspectGif89a(
  Uint8List bytes,
) {
  expect(bytes.length, greaterThan(32));
  expect(String.fromCharCodes(bytes.sublist(0, 6)), equals('GIF89a'));
  expect(bytes.last, equals(0x3B));
  final width = bytes[6] | (bytes[7] << 8);
  final height = bytes[8] | (bytes[9] << 8);
  final packed = bytes[10];
  var pos = 13;
  if ((packed & 0x80) != 0) {
    final gctCount = 1 << ((packed & 0x07) + 1);
    pos += gctCount * 3;
  }
  var frameCount = 0;
  var totalDelayCs = 0;
  while (pos < bytes.length) {
    final marker = bytes[pos++];
    if (marker == 0x3B) break;
    if (marker == 0x21) {
      if (pos >= bytes.length) break;
      final label = bytes[pos++];
      if (label == 0xF9 && pos + 5 < bytes.length && bytes[pos] == 0x04) {
        final delayCs = bytes[pos + 2] | (bytes[pos + 3] << 8);
        totalDelayCs += delayCs;
        pos += 6;
        continue;
      }
      while (pos < bytes.length) {
        final subLen = bytes[pos++];
        if (subLen == 0) break;
        pos += subLen;
      }
    } else if (marker == 0x2C) {
      frameCount += 1;
      if (pos + 9 > bytes.length) break;
      final imgPacked = bytes[pos + 8];
      pos += 9;
      if ((imgPacked & 0x80) != 0) {
        final lctCount = 1 << ((imgPacked & 0x07) + 1);
        pos += lctCount * 3;
      }
      if (pos >= bytes.length) break;
      pos += 1; // LZW min code size
      while (pos < bytes.length) {
        final subLen = bytes[pos++];
        if (subLen == 0) break;
        pos += subLen;
      }
    } else {
      break;
    }
  }
  return (
    width: width,
    height: height,
    frameCount: frameCount,
    totalDelayCs: totalDelayCs,
  );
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
  String script = _kEightSecondSong,
}) async {
  final dir = Directory.systemTemp.createTempSync('tona_m40_8g_${tag}_');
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

const List<Key> _kAllFormatTileKeys = <Key>[
  Key('export_studio_wav_btn'),
  Key('export_studio_flac_btn'),
  Key('export_studio_stems_zip_btn'),
  Key('export_studio_midi_btn'),
  Key('export_studio_als_btn'),
  Key('export_studio_video_btn'),
  Key('export_studio_gif_btn'),
  Key('export_studio_tona_btn'),
];

final List<Key> _kCoreOptionPillKeys = <Key>[
  const Key('export_studio_scope_full'),
  const Key('export_studio_scope_loop'),
  const Key('export_studio_scope_section_intro'),
  const Key('export_studio_scope_section_drop'),
  for (final sr in kStudioExportSampleRatesHz) Key('export_studio_sr_$sr'),
  for (final bits in kStudioExportBitDepths) Key('export_studio_bits_$bits'),
  const Key('export_studio_dither_toggle'),
  for (final norm in StudioAudioNormalizationMode.values)
    Key('export_studio_norm_${norm.wireSlug}'),
  const Key('export_studio_stems_flac_toggle'),
];

final List<Key> _kVideoOptionPillKeys = <Key>[
  const Key('export_studio_video_fmt_webm'),
  const Key('export_studio_aspect_16_9'),
  const Key('export_studio_aspect_9_16'),
  const Key('export_studio_aspect_1_1'),
  const Key('export_studio_fps_30'),
  const Key('export_studio_fps_60'),
];

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M40.8g — Compact Above-the-Fold Export Modal, Fast GIF, Chorus Wave & Macro/Modulator Separation',
    () {
      testWidgets(
        '1. [P0] ExportStudioModal renders 4x2 format grid & compact horizontal pills (< 220px) 100% above the fold (rect.bottom <= 820) at 1440x900 & 1280x720 without scrolling',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1440, 900));
          final ctrl = await _createFfiController('modal_geometry');

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: StudioThemeScope(
                  theme: ctrl.themeManager.theme,
                  themeManager: ctrl.themeManager,
                  child: Builder(
                    builder:
                        (BuildContext ctx) => Center(
                          child: TextButton(
                            key: const Key('open_web_modal'),
                            onPressed:
                                () => showDialog<void>(
                                  context: ctx,
                                  builder:
                                      (_) => StudioThemeScope(
                                        theme: ctrl.themeManager.theme,
                                        themeManager: ctrl.themeManager,
                                        child: ExportStudioModal(
                                          controller: ctrl,
                                          isWebOverride: true,
                                        ),
                                      ),
                                ),
                            child: const Text('Open'),
                          ),
                        ),
                  ),
                ),
              ),
            ),
          );
          await _settle(tester);
          await tester.tap(find.byKey(const Key('open_web_modal')));
          await _settle(tester);
          expect(tester.takeException(), isNull);

          final modalMaterial =
              find
                  .descendant(
                    of: find.byKey(const Key('export_studio_modal')),
                    matching: find.byType(Material),
                  )
                  .first;
          final modalRect = tester.getRect(modalMaterial);
          expect(modalRect.top, greaterThanOrEqualTo(0.0));
          expect(modalRect.bottom, lessThanOrEqualTo(820.0));

          // All 8 Export Format tiles sit above the fold (rect.bottom <= 820) without scrolling
          // in a crisp 4x2 horizontal grid!
          final tileRects = <Rect>[];
          for (final key in _kAllFormatTileKeys) {
            final finder = find.byKey(key);
            expect(finder, findsOneWidget, reason: 'Missing $key');
            final rect = tester.getRect(finder);
            expect(rect.top, greaterThanOrEqualTo(modalRect.top));
            expect(
              rect.bottom,
              lessThanOrEqualTo(modalRect.bottom),
              reason: '$key overflowed modal vertically without scrolling',
            );
            expect(
              rect.bottom,
              lessThanOrEqualTo(820.0),
              reason: '$key must sit above the fold (<= 820) at 1440x900',
            );
            expect(rect.height, greaterThanOrEqualTo(28.0));
            tileRects.add(rect);
          }
          // Verify 4x2 layout: first 4 share row 1 top, next 4 share row 2 top
          for (var i = 1; i < 4; i++) {
            expect(tileRects[i].top, closeTo(tileRects[0].top, 1.0));
            expect(tileRects[i].left, greaterThan(tileRects[i - 1].right));
          }
          expect(tileRects[4].top, greaterThan(tileRects[0].bottom));
          for (var i = 5; i < 8; i++) {
            expect(tileRects[i].top, closeTo(tileRects[4].top, 1.0));
            expect(tileRects[i].left, greaterThan(tileRects[i - 1].right));
          }

          // Preserve all required 8 format tiles on the default clean Export tab
          for (final label in const <String>[
            'WAV Master',
            'FLAC Lossless',
            'Stems ZIP',
            'MIDI File (.mid)',
            'Live Set (.als)',
            'Video (WebM)',
            'Animated GIF',
            'Project (.tona)',
          ]) {
            expect(
              find.text(label),
              findsOneWidget,
              reason: 'Missing "$label"',
            );
          }

          // Default state keeps Video & Visuals collapsed and Import controls on the separate tab
          expect(
            find.byKey(const Key('export_studio_toggle_video_options')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('export_studio_aspect_16_9')),
            findsNothing,
          );

          // Every core option pill is intrinsic compact (< 220px wide, >= 28px tall) AND visible above the fold!
          for (final key in _kCoreOptionPillKeys) {
            final finder = find.byKey(key);
            expect(finder, findsOneWidget, reason: 'Missing pill $key');
            final rect = tester.getRect(finder);
            expect(
              rect.width,
              lessThan(220.0),
              reason: 'Pill $key expanded to full width (${rect.width}px)',
            );
            expect(rect.height, greaterThanOrEqualTo(28.0));
            expect(
              rect.bottom,
              lessThanOrEqualTo(820.0),
              reason:
                  'Core option pill $key pushed below fold (${rect.bottom})',
            );
          }

          // Expanding Video & Visuals reveals compact video pills + Scene dropdown ("From Script") above the fold
          await tester.tap(
            find.byKey(const Key('export_studio_toggle_video_options')),
          );
          await _settle(tester);
          expect(find.text('From Script'), findsOneWidget);
          for (final key in _kVideoOptionPillKeys) {
            final finder = find.byKey(key);
            expect(finder, findsOneWidget, reason: 'Missing video pill $key');
            final rect = tester.getRect(finder);
            expect(rect.width, lessThan(220.0));
            expect(rect.height, greaterThanOrEqualTo(28.0));
            expect(rect.bottom, lessThanOrEqualTo(820.0));
          }

          // Switching to Import & Files tab reveals MIDI (Append) & mode pills
          await tester.tap(find.byKey(const Key('export_studio_tab_import')));
          await _settle(tester);
          expect(find.text('MIDI (Append)'), findsOneWidget);
          expect(
            find.byKey(const Key('export_studio_midi_mode_append')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('export_studio_midi_mode_new')),
            findsOneWidget,
          );
          await tester.tap(find.byKey(const Key('export_studio_tab_export')));
          await _settle(tester);
          // Verify Sample Rate pills share ONE single horizontal row!
          final sr44 = tester.getRect(
            find.byKey(const Key('export_studio_sr_44100')),
          );
          final sr96 = tester.getRect(
            find.byKey(const Key('export_studio_sr_96000')),
          );
          expect(sr96.top, closeTo(sr44.top, 1.0));
          expect(sr96.left, greaterThan(sr44.right));

          // Verify 1280x720 compact desktop ALSO keeps all 8 format buttons 100% visible without scrolling!
          await tester.binding.setSurfaceSize(const Size(1280, 720));
          tester.view.physicalSize = const Size(1280, 720);
          await _settle(tester);
          expect(tester.takeException(), isNull);
          final modal1280 = tester.getRect(
            find
                .descendant(
                  of: find.byKey(const Key('export_studio_modal')),
                  matching: find.byType(Material),
                )
                .first,
          );
          for (final key in _kAllFormatTileKeys) {
            final rect = tester.getRect(find.byKey(key));
            expect(rect.bottom, lessThanOrEqualTo(modal1280.bottom));
            expect(rect.bottom, lessThanOrEqualTo(700.0));
          }
        },
      );

      testWidgets(
        '2. [P0] Animated GIF export preserves exact 16:9 / 1:1 / 9:16 aspect & full unclipped 8.0s duration at 12 FPS, and bridge timeout extends exports to 180s',
        (WidgetTester tester) async {
          // Verify bridge command timeout table: 180s for long offline renders/exports/heavy imports, 12s for interactive
          const heavyBridgeCommands = <String>[
            'export_file',
            'export_video',
            'export_stems_zip',
            'export_audio_flac',
            'export_flac_audio',
            'export_seekable_tona_bundle_v3',
            'export_tona_bundle',
            'export_tona_bundle_v3',
            'export_ableton_als',
            'export_midi_smf',
            'import_project_bundle',
            'import_seekable_tona_bundle_v3',
            'import_tona_bundle',
            'import_tona_bundle_v3',
            'import_midi_bytes',
            'import_midi',
            'import_midi_smf',
            'import_als_xml',
            'import_als_bytes',
            'import_ableton_als',
            'load_custom_sample_wav',
            'load_custom_sample_flac',
            'get_mipmap_waveform_pyramid',
            'render_offline_audio',
            'bounce_in_place',
            'freeze_track',
            'consolidate_selection',
            'consolidate_clips',
            'render_comp_takes',
          ];
          for (final cmd in heavyBridgeCommands) {
            expect(
              resolveStudioBridgeCommandTimeout(<String, Object?>{
                'cmd': cmd,
              }, isRealBrowserWorker: true),
              equals(const Duration(seconds: 180)),
              reason: '$cmd must use 180s long export/import timeout',
            );
            expect(
              resolveStudioBridgeCommandTimeout(<String, Object?>{
                'cmd': 'dispatch_studio_event',
                'event': <String, Object?>{'event_kind': cmd},
              }, isRealBrowserWorker: true),
              equals(const Duration(seconds: 180)),
              reason: 'dispatch_studio_event($cmd) must use 180s timeout',
            );
          }
          for (final interactive in const <String>[
            'get_workspace_lens',
            'load_script',
            'scrub_in_code_value',
            'note_off',
          ]) {
            expect(
              resolveStudioBridgeCommandTimeout(<String, Object?>{
                'cmd': interactive,
              }, isRealBrowserWorker: true),
              equals(const Duration(seconds: 12)),
              reason: '$interactive must stay snappy at 12s',
            );
          }

          await _configureViewport(tester, const Size(1440, 900));
          final ctrl = await _createFfiController('gif_aspect_dur');
          expect(ctrl.computeFullSongDurationSeconds(), closeTo(8.0, 0.05));

          final savedGifs = <Uint8List>[];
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
                      expect(name, endsWith('.gif'));
                      expect(mime, equals('image/gif'));
                      savedGifs.add(Uint8List.fromList(bytes));
                    },
                  ),
                ),
              ),
            ),
          );
          await _settle(tester);
          await tester.tap(
            find.byKey(const Key('export_studio_toggle_video_options')),
          );
          await _settle(tester);

          for (final spec in const <({Key aspectKey, int w, int h})>[
            (
              aspectKey: Key('export_studio_aspect_16_9'),
              w: kStudioGifLandscapeWidth,
              h: kStudioGifLandscapeHeight,
            ),
            (
              aspectKey: Key('export_studio_aspect_1_1'),
              w: kStudioGifSquareSize,
              h: kStudioGifSquareSize,
            ),
            (
              aspectKey: Key('export_studio_aspect_9_16'),
              w: kStudioGifVerticalWidth,
              h: kStudioGifVerticalHeight,
            ),
          ]) {
            savedGifs.clear();
            await tester.tap(find.byKey(spec.aspectKey));
            await _settle(tester);
            await tester.tap(find.byKey(const Key('export_studio_gif_btn')));
            await tester.pumpAndSettle();
            expect(savedGifs, hasLength(1));
            final info = _inspectGif89a(savedGifs.single);
            expect(info.width, equals(spec.w));
            expect(info.height, equals(spec.h));
            expect(info.frameCount, equals(96)); // 8.0s * 12.0 FPS
            expect(
              info.totalDelayCs,
              equals(800),
            ); // Exact 8.00s Bresenham sum!
          }
        },
      );

      testWidgets(
        '3. [P1] Chorus uses StereoChorusModulationPainter (0 gears), macro never spawns fake LFO chips, and knob arcs render clean 4px dot + Tooltip with 0 overlapping text',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1440, 900));
          final ctrl = await _createFfiController('chorus_and_macro');
          ctrl.selectInstrument('lead');

          await tester.pumpWidget(
            TonaLiveStudioApp(controller: ctrl, initialShowCodeEditor: false),
          );
          await _settle(tester);
          expect(tester.takeException(), isNull);

          // Open Devices tab in Bottom Detail Tray (Device Rack is its own tab)
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
          await _settle(tester);
          expect(tester.takeException(), isNull);

          // A. `macro energy = 0.62 { lead.cutoff: 400hz..5khz }` must NEVER spawn fake LFO ModulatorEntry chips!
          final leadIdx = ctrl.lens.instruments.indexWhere(
            (i) => i.instrumentId == 'lead',
          );
          expect(leadIdx, greaterThanOrEqualTo(0));
          final leadTrackId = TrackId(leadIdx + 1);
          final leadDevSlice = ctrl.store.devicesSlice!.trackDevices
              .singleWhere((TrackDevicesEntry td) => td.trackId == leadTrackId);
          expect(
            leadDevSlice.modulators,
            isEmpty,
            reason:
                'macro block must never be misclassified as LFO ModulatorEntry',
          );
          expect(find.textContaining('960.0kHz'), findsNothing);
          expect(find.textContaining('LFO 1'), findsNothing);

          // B. Macro STILL populates userMacros AND illuminates Cutoff knob modulation range arc + 4px dot + Tooltip (0 text on knob)!
          expect(
            ctrl.lens.trackModulators.any(
              (m) => m.kind.toLowerCase() == 'macro' && m.name == 'energy',
            ),
            isTrue,
          );
          final cutoffRing = tester
              .widgetList<ModulatedKnobRing>(find.byType(ModulatedKnobRing))
              .firstWhere((r) => r.paramName.toLowerCase() == 'cutoff');
          expect(cutoffRing.modDepth, greaterThan(0.14));
          expect(cutoffRing.tooltipMessage, contains('Macro: energy'));
          expect(cutoffRing.tooltipMessage, contains('400hz..5khz'));

          final cutoffDot = find.byKey(const Key('mod_badge_cutoff'));
          expect(cutoffDot, findsOneWidget);
          final dotSize = tester.getSize(cutoffDot);
          expect(dotSize.width, equals(4.0));
          expect(dotSize.height, equals(4.0));
          expect(
            find.descendant(of: cutoffDot, matching: find.byType(Text)),
            findsNothing,
            reason:
                'Knob modulation indicator must be a clean 4px dot with zero text',
          );
          expect(find.byKey(const Key('mod_tooltip_cutoff')), findsOneWidget);

          // Open Macros strip -> confirms `energy` macro knob is rendered cleanly
          final macrosToggle = find.byKey(
            const Key('device_rack_macros_toggle_btn'),
          );
          if (macrosToggle.evaluate().isNotEmpty) {
            await tester.tap(macrosToggle);
            await _settle(tester);
            expect(find.textContaining('energy'), findsWidgets);
          }

          // C. Chorus device card renders StereoChorusModulationPainter with 'device_visualizer_modulation_*' key (zero gear widgets!)
          expect(
            find.byWidgetPredicate(
              (Widget w) => (w.key?.toString() ?? '').contains(
                'device_visualizer_gears_',
              ),
            ),
            findsNothing,
            reason:
                'Chorus/modulation cards must never mount legacy gear visualizers',
          );
          expect(
            find.byWidgetPredicate(
              (Widget w) => (w.key?.toString() ?? '').contains(
                'device_visualizer_modulation_',
              ),
            ),
            findsWidgets,
          );
          final allCustomPaints = tester.widgetList<CustomPaint>(
            find.byType(CustomPaint),
          );
          final chorusPaints =
              allCustomPaints
                  .where((cp) => cp.painter is StereoChorusModulationPainter)
                  .map((cp) => cp.painter! as StereoChorusModulationPainter)
                  .toList();
          expect(chorusPaints, isNotEmpty);
          expect(chorusPaints.first.isFrozen, isFalse);
          expect(chorusPaints.first.depthNorm, greaterThan(0.0));
          expect(chorusPaints.first.mixNorm, greaterThan(0.0));

          // D. Load script combining `macro` + real `Lfo` + real `EnvFollow` -> ONLY the 2 real modulators
          //    populate `ModulatorEntry` (and Phaser also uses StereoChorusModulationPainter, zero gears)!
          ctrl.loadScript(_kCombinedMacroAndRealModsSong, quantized: false);
          ctrl.selectInstrument('lead');
          await _settle(tester);
          expect(tester.takeException(), isNull);

          final leadIdx2 = ctrl.lens.instruments.indexWhere(
            (i) => i.instrumentId == 'lead',
          );
          expect(leadIdx2, greaterThanOrEqualTo(0));
          final leadTrackId2 = TrackId(leadIdx2 + 1);
          final leadMods2 =
              ctrl.store.devicesSlice!.trackDevices
                  .singleWhere(
                    (TrackDevicesEntry td) => td.trackId == leadTrackId2,
                  )
                  .modulators;
          expect(leadMods2, hasLength(2));
          expect(
            leadMods2.map((ModulatorEntry m) => m.modulatorType).toSet(),
            equals(const <String>{'LFO', 'EnvFollow'}),
          );
          for (final ModulatorEntry m in leadMods2) {
            expect(m.depth.abs(), lessThanOrEqualTo(1.0));
          }

          // Verify mounted rack with LFO + EnvFollow still has ZERO text inside mod_badge_* and exposes Tooltips!
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 1440,
                  height: 240,
                  child: HardwareDeviceRackStrip(
                    controller: ctrl,
                    studioTheme: StudioThemeData.nordicObsidian,
                  ),
                ),
              ),
            ),
          );
          await _settle(tester);
          expect(find.byKey(const Key('mod_badge_cutoff')), findsOneWidget);
          expect(
            find.descendant(
              of: find.byKey(const Key('mod_badge_cutoff')),
              matching: find.byType(Text),
            ),
            findsNothing,
          );
          expect(find.byKey(const Key('mod_tooltip_cutoff')), findsOneWidget);
          expect(
            find.byWidgetPredicate(
              (Widget w) => (w.key?.toString() ?? '').contains(
                'device_visualizer_gears_',
              ),
            ),
            findsNothing,
          );
          expect(
            tester
                .widgetList<CustomPaint>(find.byType(CustomPaint))
                .any((cp) => cp.painter is StereoChorusModulationPainter),
            isTrue,
          );
        },
      );

      testWidgets(
        '4. [P1] HTML5 OS file drop accepts .als and .tona project bundles and placeDroppedAudioFilesOnTimeline routes them cleanly',
        (WidgetTester tester) async {
          expect(isSupportedOsDropFileName('song.als'), isTrue);
          expect(isSupportedOsDropFileName('CLUB_SET.ALS'), isTrue);
          expect(isSupportedOsDropFileName('bundle.tona'), isTrue);
          expect(isSupportedOsDropFileName('Session_v3.TONA'), isTrue);
          expect(isSupportedOsDropFileName('bundle.vibe'), isTrue);
          expect(isSupportedOsDropFileName('Session_v3.VIBE'), isTrue);
          expect(isSupportedOsDropFileName('hook.mid'), isTrue);
          expect(isSupportedOsDropFileName('stem.wav'), isTrue);
          expect(isSupportedOsAudioFileName('song.als'), isFalse);
          expect(isSupportedOsAudioFileName('bundle.tona'), isFalse);
          expect(isSupportedOsAudioFileName('bundle.vibe'), isFalse);
          expect(isSupportedOsDropFileName('notes.txt'), isFalse);

          final srcCtrl = await _createFfiController(
            'os_drop_src',
            script: '''
bpm: 132
arp_lead = PolySynth(waveform: #saw, cutoff: 1900hz, gain: 0.55)
#riff 2bars {
    arp_lead [E4:4 G4:4 B4:4 D5:4]
}
song {
    #riff
}
''',
          );
          final alsBytes = await srcCtrl.exportAbletonAls(bpm: 132.0);
          final tonaBytes = await srcCtrl.exportTonaBundleV3();
          expect(alsBytes.sublist(0, 2), equals(const <int>[0x1F, 0x8B]));
          expect(String.fromCharCodes(tonaBytes.sublist(0, 4)), equals('TONA'));

          final dstCtrl = await _createFfiController(
            'os_drop_dst',
            script:
                'bpm: 96\nsub = PolySynth(cutoff: 220hz)\n#a 1bar {\n    sub [C2:4]\n}\nsong {\n    #a\n}\n',
          );
          expect(dstCtrl.lens.bpm, closeTo(96.0, 0.1));

          // Drop song.als -> routes to importAbletonAls and restores 132 BPM Live Set!
          final alsTracks = await dstCtrl.placeDroppedAudioFilesOnTimeline(
            files: <OsDroppedAudioFile>[
              OsDroppedAudioFile(
                fileName: 'song.als',
                bytes: alsBytes,
                mimeType: 'application/x-ableton-live-set',
              ),
            ],
            dropBeat: 0.0,
          );
          expect(alsTracks, isNotEmpty);
          expect(dstCtrl.lens.bpm, closeTo(132.0, 0.5));
          expect(dstCtrl.lastStatusBanner, equals('Imported Live Set (.als)'));

          // Reset back to 96 BPM, then drop bundle.tona -> routes to importProjectBundle / importTonaBundleV3!
          dstCtrl.loadScript(
            'bpm: 96\nsub = PolySynth(cutoff: 220hz)\n#a 1bar {\n    sub [C2:4]\n}\nsong {\n    #a\n}\n',
            quantized: false,
          );
          expect(dstCtrl.lens.bpm, closeTo(96.0, 0.1));

          final tonaTracks = await dstCtrl.placeDroppedAudioFilesOnTimeline(
            files: <OsDroppedAudioFile>[
              OsDroppedAudioFile(
                fileName: 'bundle.tona',
                bytes: tonaBytes,
                mimeType: 'application/x-tona-bundle',
              ),
            ],
            dropBeat: 0.0,
          );
          expect(tonaTracks, contains('arp_lead'));
          expect(dstCtrl.lens.bpm, closeTo(132.0, 0.5));
          expect(dstCtrl.lastStatusBanner, equals('Imported .tona Bundle'));

          // Plain List<int> (non-Uint8List) inputs also coerce cleanly in importAbletonAls & importProjectBundle!
          expect(
            await dstCtrl.importAbletonAls(List<int>.of(alsBytes)),
            isTrue,
          );
          expect(
            await dstCtrl.importProjectBundle(List<int>.of(tonaBytes)),
            isTrue,
          );
        },
      );
    },
  );
}
