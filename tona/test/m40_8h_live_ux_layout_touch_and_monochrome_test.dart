import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/arranger/sample_timeline_clip_view.dart';
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/live_arranger/live_scene_clip_launcher_grid.dart';
import 'package:tona/src/features/preferences/preferences_modal.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/automation_lanes_view.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';
import 'package:tona/src/features/studio/mobile_pad_performance_view.dart';

import 'test_font_loader.dart';

const String _kM408hStudioScript = '''
bpm: 126
root: C3
scale: #minor

sub = Sub(cutoff: 380hz, res: 0.25)
lead = PolySynth(waveform: #saw, cutoff: 1800hz, res: 0.30)
  .reverb(room_size: 0.50, mix: 0.24)
kick = Drum()
snare = Drum()
hat = Drum()
clap = Drum()

#intro 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [_ x _ x  _ x _ x  _ x _ x  _ x _ x]
    clap  [_ _ _ _  _ _ _ _  _ _ _ _  X _ _ x]
    sub   [C2 _ _ C2  Eb2 _ F2 _  C2 _ _ C2  G1 _ Bb1 _]
    lead  [C4 Eb4 G4 Bb4  C5 _ G4 _  F4 Ab4 C5 _  G4 _ Eb4 _]
}

#drop 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [x x x x  x x x x  x x x x  x x x x]
    clap  [_ _ _ _  X _ _ _  _ _ _ _  X _ x _]
    sub   [C2 C2 _ Eb2  F2 _ G2 _  C2 C2 _ Bb1  Ab1 _ G1 _]
    lead  [C5 _ Bb4 G4  F4 G4 Eb4 _  C5 _ D5 Eb5  Bb4 _ G4 _]
}

song {
    #intro
    #drop
}
''';

Uint8List _buildTestMonoWav({int frames = 4410, int amplitude = 12000}) {
  final byteData = ByteData(44 + frames * 2);
  const riff = <int>[0x52, 0x49, 0x46, 0x46];
  const wave = <int>[0x57, 0x41, 0x56, 0x45];
  const fmt = <int>[0x66, 0x6D, 0x74, 0x20];
  const data = <int>[0x64, 0x61, 0x74, 0x61];
  for (int i = 0; i < 4; i++) {
    byteData.setUint8(i, riff[i]);
    byteData.setUint8(8 + i, wave[i]);
    byteData.setUint8(12 + i, fmt[i]);
    byteData.setUint8(36 + i, data[i]);
  }
  byteData.setUint32(4, 36 + frames * 2, Endian.little);
  byteData.setUint32(16, 16, Endian.little);
  byteData.setUint16(20, 1, Endian.little);
  byteData.setUint16(22, 1, Endian.little);
  byteData.setUint32(24, 44100, Endian.little);
  byteData.setUint32(28, 44100 * 2, Endian.little);
  byteData.setUint16(32, 2, Endian.little);
  byteData.setUint16(34, 16, Endian.little);
  byteData.setUint32(40, frames * 2, Endian.little);
  for (int i = 0; i < frames; i++) {
    final sample = (i % 64 < 32) ? amplitude : -amplitude;
    byteData.setInt16(44 + i * 2, sample, Endian.little);
  }
  return byteData.buffer.asUint8List();
}

Future<void> _settleUi(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 360));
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

Future<TonaStudioController> _createController(
  String tag, {
  String script = _kM408hStudioScript,
}) async {
  final dir = Directory(
    '${Directory.systemTemp.path}/tona_m40_8h_${tag}_${DateTime.now().microsecondsSinceEpoch}',
  );
  dir.createSync(recursive: true);
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  await controller.initialize(startTelemetryLoop: false);
  controller.loadScript(script, quantized: false);
  return controller;
}

void main() {
  setUpAll(loadRealTestFonts);

  group(
    'M40.8h Live-Pixel UI/UX, Responsive Layout, Touch Targets, & Monochrome Polish',
    () {
      testWidgets(
        '1. [P1] Piano Roll full toolbar renders 100% unclipped at 1440x900 and 1280x720 (including Free: On)',
        (WidgetTester tester) async {
          final controller = await _createController('pr_toolbar');
          controller.selectInstrument('lead');

          for (final Size viewport in const <Size>[
            Size(1440, 900),
            Size(1280, 720),
          ]) {
            await _configureViewport(tester, viewport);
            await tester.pumpWidget(
              TonaLiveStudioApp(
                controller: controller,
                initialShowCodeEditor: false,
              ),
            );
            await _settleUi(tester);
            expect(tester.takeException(), isNull);

            final notesTab = find.byKey(
              BottomDetailTrayKeys.patternSubModePianoRoll,
            );
            expect(notesTab, findsOneWidget);
            await tester.tap(notesTab);
            await _settleUi(tester);
            expect(tester.takeException(), isNull);

            final stripFinder = find.byKey(
              const Key('piano_roll_m39_8_tools_strip'),
            );
            // Expressive tools strip is hidden by default until toggled via Tools button
            if (stripFinder.evaluate().isEmpty) {
              await tester.tap(
                find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
              );
              await _settleUi(tester);
            }
            expect(stripFinder, findsOneWidget);
            final stripRect = tester.getRect(stripFinder);

            const requiredToolbarKeys = <Key>[
              Key('piano_roll_select_tool_btn'),
              Key('piano_roll_pencil_tool_btn'),
              Key('piano_roll_brush_tool_btn'),
              Key('piano_roll_grid_1_8_btn'),
              Key('piano_roll_grid_1_16_btn'),
              Key('piano_roll_grid_1_32_btn'),
              Key('piano_roll_grid_1_8t_btn'),
              Key('piano_roll_grid_1_16t_btn'),
              Key('piano_roll_ratchet_1_btn'),
              Key('piano_roll_ratchet_4_btn'),
              Key('piano_roll_nudge_left_btn'),
              Key('piano_roll_nudge_readout'),
              Key('piano_roll_nudge_right_btn'),
              Key('piano_roll_record_mode_btn'),
              Key('piano_roll_record_quantize_btn'),
              Key('piano_roll_retroactive_capture_btn'),
              Key('piano_roll_offgrid_snap_btn'),
              Key('piano_roll_humanize_btn'),
              Key('piano_roll_strum_btn'),
              Key('piano_roll_legato_btn'),
            ];

            for (final key in requiredToolbarKeys) {
              final finder = find.byKey(key);
              expect(
                finder,
                findsOneWidget,
                reason: 'Missing $key at $viewport',
              );
              final rect = tester.getRect(finder);
              expect(
                rect.left,
                greaterThanOrEqualTo(stripRect.left - 0.5),
                reason:
                    '$key clipped on left at $viewport ($rect vs $stripRect)',
              );
              expect(
                rect.right,
                lessThanOrEqualTo(stripRect.right + 0.5),
                reason:
                    '$key sliced/clipped at right edge at $viewport ($rect vs $stripRect)',
              );
            }

            // Toggle Free -> Free: On and verify Legato at the far right still fits 100% unclipped.
            await tester.tap(
              find.byKey(const Key('piano_roll_offgrid_snap_btn')),
            );
            await _settleUi(tester);
            expect(find.text('Free: On'), findsOneWidget);
            final legatoRect = tester.getRect(
              find.byKey(const Key('piano_roll_legato_btn')),
            );
            expect(
              legatoRect.right,
              lessThanOrEqualTo(stripRect.right + 0.5),
              reason:
                  'Legato clipped after toggling Free: On at $viewport ($legatoRect vs $stripRect)',
            );
            await tester.tap(
              find.byKey(const Key('piano_roll_offgrid_snap_btn')),
            );
            await _settleUi(tester);
          }
        },
      );

      testWidgets(
        '2. [P1] Drum Matrix renders all 4 starter rows (kick, snare, hat, clap) unclipped in default 240px tray at 1440x900',
        (WidgetTester tester) async {
          final controller = await _createController('drum_4rows');
          await _configureViewport(tester, const Size(1440, 900));
          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          await tester.tap(
            find.byKey(BottomDetailTrayKeys.patternSubModeDrumMatrix),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          final trayRect = tester.getRect(
            find.byKey(BottomDetailTrayKeys.root),
          );
          final matrixRect = tester.getRect(
            find.byKey(AppConstants.drumMatrixGridKey),
          );

          for (final String voice in const <String>[
            'kick',
            'snare',
            'hat',
            'clap',
          ]) {
            final badgeFinder = find.byKey(Key('drum_voice_name_badge_$voice'));
            expect(
              badgeFinder,
              findsOneWidget,
              reason: 'Missing voice badge $voice',
            );
          }

          for (int pIdx = 0; pIdx < 4; pIdx++) {
            final rowCard = find.byKey(Key('drum_pattern_row_card_$pIdx'));
            expect(rowCard, findsOneWidget, reason: 'Missing drum row $pIdx');
            final rowRect = tester.getRect(rowCard);
            expect(
              rowRect.bottom,
              lessThanOrEqualTo(trayRect.bottom + 0.5),
              reason:
                  'Drum row $pIdx clipped below BottomDetailTray ($rowRect vs $trayRect)',
            );
            expect(
              rowRect.bottom,
              lessThanOrEqualTo(matrixRect.bottom + 0.5),
              reason:
                  'Drum row $pIdx clipped below DrumMatrixGrid ($rowRect vs $matrixRect)',
            );
            final firstCell = find.byKey(Key('drum_step_cell_${pIdx}_0'));
            expect(firstCell, findsOneWidget);
            final cellRect = tester.getRect(firstCell);
            expect(
              cellRect.bottom,
              lessThanOrEqualTo(trayRect.bottom + 0.5),
              reason: 'Step cell on row $pIdx clipped at tray bottom',
            );
          }

          await tester.tap(find.byKey(const Key('drum_matrix_add_voice_btn')));
          await _settleUi(tester);
          expect(tester.takeException(), isNull);
        },
      );

      testWidgets(
        '3. [P1] Mobile 390x844 enforces >= 40x40 touch targets and unclipped track/bus titles in Dark & Daylight',
        (WidgetTester tester) async {
          final controller = await _createController('mobile_touch_390');
          await _configureViewport(tester, const Size(390, 844));
          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          for (final mode in const <StudioThemeMode>[
            StudioThemeMode.nordicObsidian,
            StudioThemeMode.abletonLight,
          ]) {
            controller.setTheme(mode);
            await _settleUi(tester);
            expect(tester.takeException(), isNull);

            // 3A. Pads surface: Bank A, Bank B, Note Repeat (off..1/32), Device Rack >= 40x40, 16 pads fit.
            await tester.tap(find.byKey(const Key('compact_thumb_tab_pads')));
            await _settleUi(tester);
            expect(tester.takeException(), isNull);

            for (final Key key in const <Key>[
              Key('mobile_pad_bank_a'),
              Key('mobile_pad_bank_b'),
              Key('mobile_open_device_rack_btn'),
            ]) {
              final rect = tester.getRect(find.byKey(key));
              expect(
                rect.width,
                greaterThanOrEqualTo(40.0),
                reason: '$key width < 40 (${mode.name})',
              );
              expect(
                rect.height,
                greaterThanOrEqualTo(40.0),
                reason: '$key height < 40 (${mode.name})',
              );
            }

            for (final rate in RollRepeatRate.values.take(6)) {
              final rateFinder = find.byKey(
                Key('mobile_pad_roll_${rate.name}'),
              );
              await tester.ensureVisible(rateFinder);
              await _settleUi(tester);
              final rect = tester.getRect(rateFinder);
              expect(
                rect.width,
                greaterThanOrEqualTo(40.0),
                reason: 'roll ${rate.name} width < 40',
              );
              expect(
                rect.height,
                greaterThanOrEqualTo(40.0),
                reason: 'roll ${rate.name} height < 40',
              );
            }

            final rackBadgeDeco =
                tester
                        .widget<Container>(
                          find.byKey(
                            const Key('mobile_open_device_rack_badge'),
                          ),
                        )
                        .decoration!
                    as BoxDecoration;
            expect(rackBadgeDeco.border, isNull);

            for (int i = 0; i < 16; i++) {
              final padRect = tester.getRect(find.byKey(Key('mobile_pad_$i')));
              expect(padRect.bottom, lessThanOrEqualTo(844.0));
            }

            // 3B. Mix & FX surface: >= 40x40 touch floors, >= 92px strips, Main bus, unclipped lead/kick/snare.
            await tester.tap(find.byKey(const Key('compact_thumb_tab_mixFx')));
            await _settleUi(tester);
            expect(tester.takeException(), isNull);

            for (final Key key in const <Key>[
              Key('mobile_mix_scroll_affordance_pill'),
              Key('mobile_open_rack_sheet_button'),
              Key('mobile_mix_track_pill_sub'),
              Key('mobile_mix_track_pill_lead'),
            ]) {
              final rect = tester.getRect(find.byKey(key));
              expect(
                rect.width,
                greaterThanOrEqualTo(40.0),
                reason: '$key width < 40 (${mode.name})',
              );
              expect(
                rect.height,
                greaterThanOrEqualTo(40.0),
                reason: '$key height < 40 (${mode.name})',
              );
            }

            controller.selectInstrument('sub');
            await _settleUi(tester);
            final unselectedPillDeco =
                tester
                        .widget<Container>(
                          find.byKey(const Key('mobile_mix_track_badge_lead')),
                        )
                        .decoration!
                    as BoxDecoration;
            expect(unselectedPillDeco.border, isNull);

            final masterTitleText = tester.widget<Text>(
              find.descendant(
                of: find.byKey(const Key('in_place_master_title_badge')),
                matching: find.byType(Text),
              ),
            );
            expect(masterTitleText.data, equals('Main'));

            for (final (int idx, String trackId) in const <(int, String)>[
              (1, 'lead'),
              (2, 'kick'),
              (3, 'snare'),
            ]) {
              final stripFinder = find.byKey(Key('in_place_strip_$trackId'));
              await tester.ensureVisible(stripFinder);
              await _settleUi(tester);
              final stripRect = tester.getRect(stripFinder);
              expect(stripRect.width, greaterThanOrEqualTo(92.0));

              final titleBadgeFinder = find.byKey(
                Key('in_place_strip_title_badge_$trackId'),
              );
              final titleText = tester.widget<Text>(
                find.descendant(
                  of: titleBadgeFinder,
                  matching: find.byType(Text),
                ),
              );
              expect(titleText.data, equals('${idx + 1}. $trackId'));
              final titleParaRect = tester.getRect(
                find.descendant(
                  of: titleBadgeFinder,
                  matching: find.byType(Text),
                ),
              );
              expect(
                titleParaRect.width,
                greaterThanOrEqualTo((3 + trackId.length) * 5.2),
                reason: '${titleText.data} truncated inside narrow badge',
              );

              final busText = tester.widget<Text>(
                find.descendant(
                  of: find.byKey(Key('in_place_vertical_bus_badge_$trackId')),
                  matching: find.byType(Text),
                ),
              );
              expect(busText.data, equals('Main'));

              for (final Key ctlKey in <Key>[
                Key('mobile_mix_pan_$trackId'),
                Key('in_place_mute_$trackId'),
                Key('in_place_solo_$trackId'),
                Key('in_place_arm_$trackId'),
              ]) {
                final ctlRect = tester.getRect(find.byKey(ctlKey));
                expect(
                  ctlRect.width,
                  greaterThanOrEqualTo(40.0),
                  reason: '$ctlKey width < 40 (${mode.name})',
                );
                expect(
                  ctlRect.height,
                  greaterThanOrEqualTo(40.0),
                  reason: '$ctlKey height < 40 (${mode.name})',
                );
              }
            }
          }
        },
      );

      testWidgets(
        '4. [P1] Code Editor snaps clip height to >= 20 full lines at 1280x720 & autocomplete is borderless + deduplicated',
        (WidgetTester tester) async {
          final lines35 = List<String>.generate(
            35,
            (int i) =>
                i == 0
                    ? 'bpm: 128'
                    : (i == 1
                        ? 'lead = PolySynth(waveform: #saw, cutoff: 1400hz)'
                        : '// Code line ${i + 1}'),
          ).join('\n');
          final controller = await _createController(
            'editor_1280',
            script: lines35,
          );

          await _configureViewport(tester, const Size(1280, 720));
          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);
          await tester.tap(find.byKey(const Key('view_switcher_code')));
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          final editableFinder = find.descendant(
            of: find.byType(TonaCodeEditorPanel),
            matching: find.byType(EditableText),
          );
          expect(editableFinder, findsOneWidget);
          final editable = tester.widget<EditableText>(editableFinder);
          final editableRect = tester.getRect(editableFinder);
          final styleLineH =
              (editable.style.fontSize ?? 13.5) *
              (editable.style.height ?? 1.36);
          final visibleLines = editableRect.height / styleLineH;
          expect(visibleLines, greaterThanOrEqualTo(20.0));

          controller.loadScript('lead = Poly', quantized: false);
          controller.updateCursorOffset('lead = Poly'.length);
          controller.refreshCompletions('lead = Poly'.length);
          await _settleUi(tester);

          await tester.tap(find.byKey(AppConstants.codeEditorTextFieldKey));
          await tester.pump();
          await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.space);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.space);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
          await _settleUi(tester);

          final popupFinder = find.byKey(
            const Key('code_editor_autocomplete_popup'),
          );
          expect(popupFinder, findsOneWidget);
          final popupRect = tester.getRect(popupFinder);
          expect(popupRect.width, lessThanOrEqualTo(460.0));
          expect(popupRect.right, lessThanOrEqualTo(1280.0));

          final popupContainer = tester.widget<Container>(
            find
                .descendant(of: popupFinder, matching: find.byType(Container))
                .first,
          );
          final popupDeco = popupContainer.decoration! as BoxDecoration;
          expect(popupDeco.border, isNull);

          final itemLabels = <String>[];
          for (final el
              in find
                  .descendant(
                    of: find.byKey(const Key('code_editor_autocomplete_list')),
                    matching: find.byType(Text),
                  )
                  .evaluate()) {
            final txt = (el.widget as Text).data ?? '';
            final keyStr =
                el
                    .findAncestorWidgetOfExactType<Container>()
                    ?.key
                    ?.toString() ??
                '';
            if (keyStr.contains('autocomplete_popup_label_badge_')) {
              itemLabels.add(txt.toLowerCase());
            }
          }
          expect(itemLabels.toSet().length, equals(itemLabels.length));
        },
      );

      testWidgets(
        '5. [P1] Sample Browser >= 130px titles, compact Live cell summaries, non-overlapping Top-Bar LUFS, & raw session hash title guard',
        (WidgetTester tester) async {
          expect(
            compactLiveLauncherPatternSummary(
              '[_ _ _ _ X _ _ _ _ _ _ _ X _ _ _]',
            ),
            equals('[_ X _ X _]'),
          );
          expect(
            compactLiveLauncherPatternSummary('[     X     X    ]'),
            equals('[X X]'),
          );

          expect(isRawSessionHashOrSlugTitle('e2e-collab-1732589123'), isTrue);
          expect(isRawSessionHashOrSlugTitle('/#s=9f8a7b6c5d4e'), isTrue);
          expect(
            isRawSessionHashOrSlugTitle('550e8400-e29b-41d4-a716-446655440000'),
            isTrue,
          );
          expect(isRawSessionHashOrSlugTitle('a3f901c8b2e4d710'), isTrue);
          expect(isRawSessionHashOrSlugTitle('m409auditmwx82n34'), isTrue);
          expect(isRawSessionHashOrSlugTitle('Midnight Jam'), isFalse);
          expect(
            resolveCleanTopBarProjectTitle('m409auditmwx82n34'),
            equals('Untitled Session'),
          );
          expect(
            resolveCleanTopBarProjectTitle(
              'e2e-live-room-1732589123',
              activePresetName: 'Neon Horizon',
            ),
            equals('Neon Horizon'),
          );
          expect(
            resolveCleanTopBarProjectTitle('/#s=9f8a7b6c5d4e'),
            equals('Untitled Session'),
          );

          final controller = await _createController('browser_lufs_live');
          controller.collab.setSessionTitle('e2e-share-99887766');

          await _configureViewport(tester, const Size(1440, 900));
          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);

          final titleWidget = tester.widget<Text>(
            find.byKey(const Key('top_bar_project_title')),
          );
          expect(titleWidget.data, isNot(contains('e2e-share-99887766')));

          // Simplified Top Bar shows compact stereo L/R meter when playing and omits LUFS text clutter.
          controller.play();
          controller.telemetryNotifier.value = const RuntimeTelemetryFrame(
            isRunning: true,
            bpm: 126.0,
            currentBeat: 2.0,
            loopLengthBeats: 16.0,
            activeSection: 'intro',
            peakL: 0.65,
            peakR: 0.62,
            rmsL: 0.42,
            rmsR: 0.40,
            phaseCorrelation: 0.92,
            momentaryLufs: -11.9,
            shortTermLufs: -12.4,
            integratedLufs: -13.0,
            cpuLoadPercent: 14.0,
            spectrumBins: <double>[],
            scopeSamples: <double>[],
          );
          await tester.pump();

          final meterRRect = tester.getRect(
            find.byKey(const Key('top_bar_master_meter_R')),
          );
          expect(find.byKey(const Key('top_bar_lufs_readout')), findsNothing);
          final browserBtnRect = tester.getRect(
            find.byKey(const Key('top_bar_toggle_browser_button')),
          );
          expect(
            browserBtnRect.left,
            greaterThanOrEqualTo(meterRRect.right),
            reason:
                'top_bar_toggle_browser_button overlapped R meter bar ($browserBtnRect vs $meterRRect)',
          );
          controller.stop();
          await tester.pump();

          if (controller.dockingEngine.isLeftCollapsed) {
            await tester.tap(
              find.byKey(const Key('top_bar_toggle_browser_button')),
            );
            await _settleUi(tester);
          }
          await tester.tap(find.byKey(LeftCollapsibleBrowserKeys.tabSamples));
          await _settleUi(tester);
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          final nameBadges = find.byWidgetPredicate(
            (Widget w) =>
                w is Container &&
                (w.key?.toString().contains('browser_item_name_badge_') ??
                    false),
          );
          expect(nameBadges, findsWidgets);
          final firstBadgeRect = tester.getRect(nameBadges.first);
          expect(
            firstBadgeRect.width,
            greaterThanOrEqualTo(130.0),
            reason: 'Sample row title space < 130px ($firstBadgeRect)',
          );

          final waveforms = find.byWidgetPredicate(
            (Widget w) =>
                w is SizedBox &&
                (w.key?.toString().contains('browser_sample_waveform_') ??
                    false),
          );
          expect(waveforms, findsWidgets);
          expect(
            tester.getSize(waveforms.first).width,
            lessThanOrEqualTo(28.0),
          );

          await tester.tap(find.byKey(const Key('view_switcher_live')));
          await _settleUi(tester);
          expect(tester.takeException(), isNull);
          final snareCellBadge = find.byKey(
            const Key('live_clip_slot_label_badge_1_snare'),
          );
          expect(snareCellBadge, findsOneWidget);
          final snareText = tester.widget<Text>(
            find.descendant(of: snareCellBadge, matching: find.byType(Text)),
          );
          expect(snareText.data, isNot(startsWith('[   ')));
          expect(snareText.overflow, equals(TextOverflow.ellipsis));
        },
      );

      testWidgets(
        '6. [P1] Clicking or brush-dragging on a take lane clamps/intersects cleanly and enables Commit Comp',
        (WidgetTester tester) async {
          const takeScript = '''
bpm: 120
vox = Audio("vox_take1.wav")
#intro 4bars {
}
song {
    1 vox Audio("vox_take1.wav") 4bars
}
''';
          final controller = await _createController(
            'take_comp',
            script: takeScript,
          );
          final wav1 = _buildTestMonoWav(frames: 4410, amplitude: 14000);
          final wav2 = _buildTestMonoWav(frames: 4410, amplitude: 20000);
          await controller.registerSampleAsset('audio/rec/vox_take1.wav', wav1);
          await controller.registerSampleAsset('audio/rec/vox_take2.wav', wav2);
          controller.hydrateSamplePeaksFromCas(
            'audio/rec/vox_take1.wav',
            wavBytes: wav1,
          );
          controller.hydrateSamplePeaksFromCas(
            'audio/rec/vox_take2.wav',
            wavBytes: wav2,
          );
          controller.selectInstrument('vox');
          controller.toggleTrackTakeLanesExpanded('vox', expanded: true);

          await _configureViewport(tester, const Size(1440, 900));
          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);

          expect(controller.activeCompSegmentsForTrack('vox'), isEmpty);

          final take1Lane = find.byKey(
            const Key('timeline_take_lane_vox_take1'),
          );
          expect(take1Lane, findsOneWidget);
          final laneTopLeft = tester.getTopLeft(take1Lane);
          await tester.dragFrom(
            laneTopLeft + const Offset(18.0, 14.0),
            const Offset(12.0, 0.0),
          );
          await _settleUi(tester);
          expect(controller.activeCompSegmentsForTrack('vox'), isNotEmpty);

          await tester.tap(
            find.byKey(const Key('timeline_clear_comp_btn_vox')),
          );
          await _settleUi(tester);
          expect(controller.activeCompSegmentsForTrack('vox'), isEmpty);

          final take2Lane = find.byKey(
            const Key('timeline_take_lane_vox_take2'),
          );
          final laneRect2 = tester.getRect(take2Lane);
          await tester.dragFrom(
            Offset(laneRect2.right - 80.0, laneRect2.center.dy),
            const Offset(40.0, 0.0),
          );
          await _settleUi(tester);
          final segs = controller.activeCompSegmentsForTrack('vox');
          expect(segs, isNotEmpty);
          expect(segs.first.takeId, equals('take2'));
          expect(segs.first.endBeat, greaterThan(segs.first.startBeat));

          final commitBtnContainer = tester.widget<Container>(
            find.descendant(
              of: find.byKey(const Key('timeline_commit_comp_btn_vox')),
              matching: find.byType(Container),
            ),
          );
          final commitDeco = commitBtnContainer.decoration! as BoxDecoration;
          expect(commitDeco.color, isNot(equals(Colors.transparent)));
        },
      );

      testWidgets(
        '7. [P2] Borderless & monochrome idle chrome sweep across Browser, Preferences, Toolbar, Automation, & Mixer in Dark & Daylight',
        (WidgetTester tester) async {
          final controller = await _createController('monochrome_sweep');
          await _configureViewport(tester, const Size(1440, 900));
          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);

          if (controller.dockingEngine.isLeftCollapsed) {
            await tester.tap(
              find.byKey(const Key('top_bar_toggle_browser_button')),
            );
            await _settleUi(tester);
          }
          await tester.tap(find.byKey(LeftCollapsibleBrowserKeys.tabSamples));
          await _settleUi(tester);
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
          await _settleUi(tester);

          await tester.tap(find.byKey(const Key('view_switcher_mix')));
          await _settleUi(tester);
          final idleLeadSendADeco =
              tester
                      .widget<Container>(
                        find.byKey(const Key('mixer_send_dial_a_lead')),
                      )
                      .decoration!
                  as BoxDecoration;
          expect(
            idleLeadSendADeco.border,
            isNull,
            reason:
                'Idle Send A dial on lead starts borderless on the 6-lane starter groove',
          );
          await tester.timedDrag(
            find.byKey(const Key('mixer_send_dial_a_lead')),
            const Offset(0.0, -150.5),
            const Duration(milliseconds: 120),
          );
          await _settleUi(tester);
          final leadStripAfterSendDrag = controller.arrangementTrackStrips
              .firstWhere((strip) => strip.trackId == 'lead');
          expect(leadStripAfterSendDrag.sendADb, closeTo(-7.0, 2.0));
          await tester.tap(find.byKey(const Key('view_switcher_arrange')));
          await _settleUi(tester);

          for (final mode in const <StudioThemeMode>[
            StudioThemeMode.nordicObsidian,
            StudioThemeMode.abletonLight,
          ]) {
            controller.setTheme(mode);
            await _settleUi(tester);
            final theme = controller.themeManager.theme;

            final hdrIcon = tester.widget<TonaSvgIcon>(
              find.byKey(LeftCollapsibleBrowserKeys.headerTitle),
            );
            expect(hdrIcon.color, equals(theme.secondaryText));

            final importBadgeDeco =
                tester
                        .widget<Container>(
                          find.byKey(const Key('browser_import_sample_badge')),
                        )
                        .decoration!
                    as BoxDecoration;
            expect(importBadgeDeco.border, isNull);

            final searchField = tester.widget<TextField>(
              find.byKey(LeftCollapsibleBrowserKeys.searchField),
            );
            final enabledBorder =
                searchField.decoration!.enabledBorder! as OutlineInputBorder;
            expect(enabledBorder.borderSide, equals(BorderSide.none));

            final unselectedCatDeco =
                tester
                        .widget<Container>(
                          find.byKey(
                            const Key('browser_category_pill_box_Drums'),
                          ),
                        )
                        .decoration!
                    as BoxDecoration;
            expect(unselectedCatDeco.border, isNull);

            for (final Key idleToolbarKey in const <Key>[
              Key('timeline_hzoom_fit_btn'),
              Key('add_track_button_pill'),
              Key('device_rack_macros_toggle_btn'),
            ]) {
              final target = find.byKey(idleToolbarKey);
              expect(target, findsOneWidget);
              final container =
                  idleToolbarKey == const Key('add_track_button_pill')
                      ? tester.widget<Container>(target)
                      : tester.widget<Container>(
                        find
                            .descendant(
                              of: target,
                              matching: find.byType(Container),
                            )
                            .first,
                      );
              expect((container.decoration! as BoxDecoration).border, isNull);
            }

            await tester.tap(find.byKey(const Key('view_switcher_mix')));
            await _settleUi(tester);
            if (find
                .byKey(const Key('mixer_send_dial_a_lead'))
                .evaluate()
                .isEmpty) {
              await tester.tap(
                find.byKey(const Key('mixer_toggle_advanced_io_btn')),
              );
              await _settleUi(tester);
            }
            final idleSubSendADeco =
                tester
                        .widget<Container>(
                          find.byKey(const Key('mixer_send_dial_a_sub')),
                        )
                        .decoration!
                    as BoxDecoration;
            expect(idleSubSendADeco.border, isNull);
            final idleLeadSendBDeco =
                tester
                        .widget<Container>(
                          find.byKey(const Key('mixer_send_dial_b_lead')),
                        )
                        .decoration!
                    as BoxDecoration;
            expect(idleLeadSendBDeco.border, isNull);
            final activeLeadSendADeco =
                tester
                        .widget<Container>(
                          find.byKey(const Key('mixer_send_dial_a_lead')),
                        )
                        .decoration!
                    as BoxDecoration;
            expect(
              activeLeadSendADeco.border,
              isNotNull,
              reason:
                  'Active Send A on lead (~-7 dB) renders an accent ring border',
            );

            await tester.tap(find.byKey(const Key('view_switcher_arrange')));
            await _settleUi(tester);
          }

          controller.setTheme(StudioThemeMode.nordicObsidian);
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: StudioThemeScope(
                  theme: StudioThemeData.nordicObsidian,
                  themeManager: controller.themeManager,
                  child: PreferencesModal(
                    initialPreferences: controller.preferences,
                    onSavePreferences: (_) {},
                    controller: controller,
                    isWebOverride: true,
                  ),
                ),
              ),
            ),
          );
          await _settleUi(tester);
          expect(find.text('Files & Export'), findsOneWidget);
          expect(find.text('Video & Stem Export'), findsOneWidget);

          final hwHeader = tester.widget<Text>(
            find.text('Audio Hardware Interface'),
          );
          final wasmHeader = tester.widget<Text>(
            find.text('WebAssembly Audio Plug-Ins'),
          );
          expect(
            hwHeader.style?.color,
            equals(StudioThemeData.nordicObsidian.secondaryText),
          );
          expect(
            wasmHeader.style?.color,
            equals(StudioThemeData.nordicObsidian.secondaryText),
          );

          final toneLabel = tester.widget<Text>(
            find.text('Calibration Test Tone: OFF'),
          );
          final wasmBtnLabel = tester.widget<Text>(
            find.text('Load WASM Plug-In'),
          );
          expect(toneLabel.style?.fontSize, equals(11.5));
          expect(wasmBtnLabel.style?.fontSize, equals(11.5));

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: Column(
                  children: <Widget>[
                    SizedBox(
                      height: 180,
                      child: AutomationLanesView(
                        trackId: const TrackId(1),
                        lanes: <AutomationLaneData>[
                          AutomationLaneData(
                            laneId: 0,
                            parameterPath: 'lead.cutoff',
                            unit: AutomationUnit.hz,
                            minValue: 20.0,
                            maxValue: 20000.0,
                            defaultValue: 1000.0,
                          ),
                        ],
                      ),
                    ),
                    SizedBox(
                      height: 90,
                      width: 320,
                      child: Stack(
                        children: <Widget>[
                          SampleTimelineClipView(
                            clip: const TimelineAudioClipData(
                              clipId: 'c1',
                              trackId: 'vox',
                              name: 'amen.wav',
                              startBeat: 0.0,
                              lengthBeats: 4.0,
                              sampleOffsetFrames: 0,
                              sampleLengthFrames: 44100,
                              gainDb: 0.0,
                              pitchSemitones: 0.0,
                              isStereo: false,
                              isMuted: false,
                              isReversed: false,
                              color: Color(0xFF38BDF8),
                              warpMode: ClipWarpMode.beats,
                              warpMarkers: <TimelineWarpMarker>[],
                              leftChannelPeaks: <double>[0.2, 0.6, 0.8, 0.4],
                              rightChannelPeaks: <double>[0.2, 0.6, 0.8, 0.4],
                            ),
                            pixelsPerBeat: 48.0,
                            height: 84.0,
                            isSelected: false,
                            isRazorToolActive: false,
                            onClipMoved: (_) {},
                            onClipTrimmed: (_, _) {},
                            onClipSplit: (_) {},
                            onWarpMarkerMoved: (_, _) {},
                            onSelectClip: () {},
                          ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
          );
          await _settleUi(tester);
          final autoCardDeco =
              tester
                      .widget<Container>(
                        find.byKey(
                          const ValueKey<String>('automation_lane_card_0'),
                        ),
                      )
                      .decoration!
                  as BoxDecoration;
          expect(autoCardDeco.border, isNull);

          final macroPillContainer = tester.widget<Container>(
            find
                .descendant(
                  of: find.byKey(const Key('timeline_macro_rack_toggle')),
                  matching: find.byType(Container),
                )
                .first,
          );
          final macroBorder =
              (macroPillContainer.decoration! as BoxDecoration).border
                  as Border?;
          expect(
            macroBorder == null || macroBorder.top.color == Colors.transparent,
            isTrue,
          );
        },
      );
    },
  );
}
